//! Function arguments that Vertex streams as scalar values at JSONPath locations
//! (`streamFunctionCallArguments`), rewritten as append-only JSON text.

use crate::urp::integerize_json_floats;
use crate::urp::stream_decode::anthropic::CustomToolInputDecoder;
use serde_json::Value;
use std::borrow::Cow;

#[derive(PartialEq)]
enum Step<'a> {
    Member(Cow<'a, str>),
    Index(usize),
}

/// The model generates its arguments in document order, so every value follows the last one and
/// only the containers around the last value are still open.
pub(super) struct PartialArgs {
    /// JSONPath of the last value in the text.
    path: String,
    /// The last value is a string. Its closing quote waits for the next path, because later
    /// fragments of the same path extend it.
    open_string: bool,
    /// Unwraps the `{"input": "..."}` function bridge of a custom tool call.
    custom_input: Option<CustomToolInputDecoder>,
}

impl PartialArgs {
    pub(super) fn new(custom: bool) -> Self {
        Self {
            path: "$".to_owned(),
            open_string: false,
            custom_input: custom.then(CustomToolInputDecoder::new),
        }
    }

    /// Appends the `partialArgs` of one `functionCall` and returns the new argument text.
    pub(super) fn push(&mut self, fragments: &[Value]) -> Result<String, String> {
        let mut json = String::new();
        for fragment in fragments {
            self.write(fragment, &mut json)?;
        }
        self.unwrap_input(json)
    }

    /// Returns the text that completes the arguments.
    pub(super) fn finish(mut self) -> Result<String, String> {
        let mut json = String::new();
        let steps = parse_path(&self.path)?;
        if steps.is_empty() {
            json.push_str("{}");
        }
        close(self.open_string, &steps, &mut json);
        let text = self.unwrap_input(json)?;
        if let Some(input) = &self.custom_input {
            input.finish()?;
        }
        Ok(text)
    }

    fn unwrap_input(&mut self, json: String) -> Result<String, String> {
        match &mut self.custom_input {
            Some(input) => input.push_fragment(&json),
            None => Ok(json),
        }
    }

    fn write(&mut self, fragment: &Value, json: &mut String) -> Result<(), String> {
        let path = fragment
            .get("jsonPath")
            .and_then(Value::as_str)
            .ok_or("Gemini partial argument has no jsonPath")?;
        // Only strings continue, and an empty string fragment can omit its `stringValue`.
        let text = fragment
            .get("stringValue")
            .and_then(Value::as_str)
            .or_else(|| will_continue(fragment).then_some(""));
        if self.open_string && path == self.path {
            json.push_str(&unterminated_string(text.unwrap_or_default())[1..]);
            return Ok(());
        }
        let (path, value) = if let Some(text) = text {
            (path, unterminated_string(text))
        } else if let Some(number) = fragment.get("numberValue") {
            // `numberValue` is a double, also for integer arguments.
            let mut number = number.clone();
            integerize_json_floats(&mut number);
            (path, number.to_string())
        } else if let Some(flag) = fragment.get("boolValue") {
            (path, flag.to_string())
        } else if fragment.get("nullValue").is_some() {
            (path, "null".to_owned())
        } else if let Some(list) = path.strip_suffix("[]") {
            // Vertex ends a container with a valueless `$.list[]` or `$.object{}`. An empty
            // container has no other fragment.
            (list, "[]".to_owned())
        } else {
            (path.strip_suffix("{}").unwrap_or(path), "{}".to_owned())
        };

        let last = parse_path(&self.path)?;
        let next = parse_path(path)?;
        let shared = last.iter().zip(&next).take_while(|(a, b)| a == b).count();
        if shared == next.len() {
            // The end of a value or container that the text already holds.
            return Ok(());
        }
        let out_of_order = || format!("Gemini partial argument is out of document order: {path}");
        if shared > 0 && shared == last.len() {
            return Err(out_of_order());
        }
        close(
            self.open_string,
            last.get(shared + 1..).unwrap_or_default(),
            json,
        );
        for (depth, step) in next.iter().enumerate().skip(shared) {
            let sibling = last.get(depth).filter(|_| depth == shared);
            json.push(match (sibling, step) {
                (None, Step::Member(_)) => '{',
                (None, Step::Index(0)) => '[',
                (Some(Step::Member(_)), Step::Member(_)) => ',',
                (Some(Step::Index(previous)), Step::Index(index)) if *index == previous + 1 => ',',
                _ => return Err(out_of_order()),
            });
            if let Step::Member(name) = step {
                json.push_str(&Value::from(&**name).to_string());
                json.push(':');
            }
        }
        json.push_str(&value);
        self.open_string = text.is_some();
        self.path = path.to_owned();
        Ok(())
    }
}

/// Whether a `functionCall` or one of its `partialArgs` announces a further fragment.
pub(super) fn will_continue(fragment: &Value) -> bool {
    fragment.get("willContinue") == Some(&Value::Bool(true))
}

/// `text` as a JSON string without its closing quote.
fn unterminated_string(text: &str) -> String {
    let mut json = Value::from(text).to_string();
    json.pop();
    json
}

/// Ends the last value and the containers that hold `steps`, innermost first.
fn close(open_string: bool, steps: &[Step<'_>], json: &mut String) {
    if open_string {
        json.push('"');
    }
    json.extend(steps.iter().rev().map(|step| match step {
        Step::Member(_) => '}',
        Step::Index(_) => ']',
    }));
}

fn parse_path(path: &str) -> Result<Vec<Step<'_>>, String> {
    let invalid = || format!("Gemini partial argument has an invalid jsonPath: {path}");
    let mut rest = path.strip_prefix('$').ok_or_else(invalid)?;
    let mut steps = Vec::new();
    while !rest.is_empty() {
        let (step, tail) = split_step(rest).ok_or_else(invalid)?;
        steps.push(step);
        rest = tail;
    }
    Ok(steps)
}

/// Splits the first `.name`, `[0]`, `['name']`, or `["name"]` off `path`.
fn split_step(path: &str) -> Option<(Step<'_>, &str)> {
    if let Some(path) = path.strip_prefix('.') {
        let end = path.find(['.', '[']).unwrap_or(path.len());
        return Some((Step::Member(Cow::Borrowed(&path[..end])), &path[end..]));
    }
    let path = path.strip_prefix('[')?;
    let mut chars = path.chars();
    let Some(quote @ ('\'' | '"')) = chars.next() else {
        let (index, rest) = path.split_once(']')?;
        return Some((Step::Index(index.parse().ok()?), rest));
    };
    let mut name = String::new();
    loop {
        match chars.next()? {
            '\\' => name.push(chars.next()?),
            c if c == quote => break,
            c => name.push(c),
        }
    }
    let rest = chars.as_str().strip_prefix(']')?;
    Some((Step::Member(Cow::Owned(name)), rest))
}
