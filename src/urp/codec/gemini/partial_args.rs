//! Function arguments that arrive as scalar values at JSONPath locations, written as JSON text
//! that only grows.

use crate::urp::tool_call_json::integerize_json_floats;
use serde_json::Value;
use std::borrow::Cow;

#[derive(Debug, PartialEq)]
enum Step<'a> {
    Member(Cow<'a, str>),
    Index(usize),
}

/// The model writes its arguments in document order. Every value therefore follows the last one,
/// and only the containers around the last one are still open.
#[derive(Debug)]
pub(super) struct PartialArgs {
    /// Location of the last value in the text.
    path: String,
    /// The last value is a string. Later fragments can extend it, so its closing quote waits for
    /// the next path.
    open_string: bool,
}

impl PartialArgs {
    pub fn new() -> Self {
        Self {
            path: "$".to_owned(),
            open_string: false,
        }
    }

    /// The text that `fragments` add. `None` when they are out of order or have no valid path.
    pub fn push(&mut self, fragments: &[Value]) -> Option<String> {
        let mut json = String::new();
        for fragment in fragments {
            self.write(fragment, &mut json)?;
        }
        Some(json)
    }

    /// The text that completes the arguments.
    pub fn finish(self) -> Option<String> {
        let steps = parse_path(&self.path)?;
        if steps.is_empty() {
            return Some("{}".to_owned());
        }
        let mut json = String::new();
        close(self.open_string, &steps, &mut json);
        Some(json)
    }

    fn write(&mut self, fragment: &Value, json: &mut String) -> Option<()> {
        let member = |camel: &str, snake: &str| fragment.get(camel).or_else(|| fragment.get(snake));
        let path = member("jsonPath", "json_path")?.as_str()?;
        let text = member("stringValue", "string_value").and_then(Value::as_str);
        // Only strings continue, and an empty fragment can leave out its value.
        let continues = member("willContinue", "will_continue") == Some(&Value::Bool(true));
        let text = text.or(continues.then_some(""));
        if self.open_string && path == self.path {
            json.push_str(&unterminated(text.unwrap_or_default())[1..]);
            return Some(());
        }
        let (path, value) = if let Some(text) = text {
            (path, unterminated(text))
        } else if let Some(number) = member("numberValue", "number_value") {
            // The provider writes integers as decimals too.
            let mut number = number.clone();
            integerize_json_floats(&mut number);
            (path, number.to_string())
        } else if let Some(flag) = member("boolValue", "bool_value") {
            (path, flag.to_string())
        } else if member("nullValue", "null_value").is_some() {
            (path, "null".to_owned())
        } else if let Some(list) = path.strip_suffix("[]") {
            // A fragment without a value ends a container. It is all there is of an empty one.
            (list, "[]".to_owned())
        } else {
            (path.strip_suffix("{}").unwrap_or(path), "{}".to_owned())
        };
        if !self.open_value(path, json)? {
            return Some(());
        }
        json.push_str(&value);
        self.open_string = text.is_some();
        self.path = path.to_owned();
        Some(())
    }

    /// Closes what the last value left open and opens what the next one needs. Returns whether the
    /// text still lacks the value.
    fn open_value(&self, path: &str, json: &mut String) -> Option<bool> {
        let last = parse_path(&self.path)?;
        let next = parse_path(path)?;
        let shared = last.iter().zip(&next).take_while(|(a, b)| a == b).count();
        if shared == next.len() {
            return Some(false);
        }
        if shared > 0 && shared == last.len() {
            return None;
        }
        let closed = last.get(shared + 1..).unwrap_or_default();
        close(self.open_string, closed, json);
        for (depth, step) in next.iter().enumerate().skip(shared) {
            let sibling = last.get(depth).filter(|_| depth == shared);
            json.push(match (sibling, step) {
                (None, Step::Member(_)) => '{',
                (None, Step::Index(0)) => '[',
                (Some(Step::Member(_)), Step::Member(_)) => ',',
                (Some(Step::Index(before)), Step::Index(index)) if *index == before + 1 => ',',
                _ => return None,
            });
            if let Step::Member(name) = step {
                json.push_str(&Value::from(&**name).to_string());
                json.push(':');
            }
        }
        Some(true)
    }
}

/// `text` as a JSON string without its closing quote.
fn unterminated(text: &str) -> String {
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

fn parse_path(path: &str) -> Option<Vec<Step<'_>>> {
    let mut rest = path.strip_prefix('$')?;
    let mut steps = Vec::new();
    while !rest.is_empty() {
        let (step, tail) = split_step(rest)?;
        steps.push(step);
        rest = tail;
    }
    Some(steps)
}

/// Splits the first `.name`, `[0]`, `['name']` or `["name"]` off a path.
fn split_step(path: &str) -> Option<(Step<'_>, &str)> {
    if let Some(path) = path.strip_prefix('.') {
        let end = path.find(['.', '[']).unwrap_or(path.len());
        return Some((Step::Member(Cow::Borrowed(&path[..end])), &path[end..]));
    }
    let path = path.strip_prefix('[')?;
    let mut letters = path.chars();
    let Some(quote @ ('\'' | '"')) = letters.next() else {
        let (index, rest) = path.split_once(']')?;
        return Some((Step::Index(index.parse().ok()?), rest));
    };
    let mut name = String::new();
    loop {
        match letters.next()? {
            '\\' => name.push(letters.next()?),
            letter if letter == quote => break,
            letter => name.push(letter),
        }
    }
    let rest = letters.as_str().strip_prefix(']')?;
    Some((Step::Member(Cow::Owned(name)), rest))
}
