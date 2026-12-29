//! Gives the calls of a response back the names and the syntax that the client knows.

use super::patch::PatchNormalizer;
use super::{Aliases, ToolId};
use crate::payload;
use crate::transforms::TransformError;
use crate::transforms::output::{Opening, OutputRule, Verdict, Words};
use crate::urp::{Node, ToolCall, ToolSyntax, tool_call_json::parse_tool_call_json};
use serde_json::Value;
use std::collections::HashMap;

type Outcome<T> = Result<T, TransformError>;

pub(super) struct Restore {
    aliases: Aliases,
    /// The calls whose arguments the client gets as free text.
    calls: HashMap<u32, Input>,
    discovery: Option<u32>,
}

impl Restore {
    pub fn new(aliases: Aliases) -> Self {
        Self {
            aliases,
            calls: HashMap::new(),
            discovery: None,
        }
    }
}

impl OutputRule for Restore {
    fn call(&mut self, index: u32, call: &mut ToolCall) {
        let id = ToolId {
            namespace: call.namespace.take(),
            name: std::mem::take(&mut call.name),
        };
        let original = self.aliases.0.get(&id);
        let known = original.map_or(&id, |original| &original.id).clone();
        call.name = known.name;
        call.namespace = known.namespace;
        let Some(original) = original else { return };
        if original.is_search {
            self.discovery = Some(index);
            return;
        }
        let is_wrapped = original.is_custom && call.syntax == ToolSyntax::Function;
        if is_wrapped {
            call.syntax = ToolSyntax::Custom;
        }
        if is_wrapped || (original.is_patch && call.syntax == ToolSyntax::Custom) {
            self.calls.entry(index).or_insert_with(|| Input {
                wrapper: is_wrapped.then(Wrapper::default),
                patch: original.is_patch.then(PatchNormalizer::default),
            });
        }
    }

    fn open(&mut self, index: u32, _: &Opening<'_>) -> Outcome<Verdict> {
        if self.discovery == Some(index) {
            // The call has one JSON object and no argument delta events.
            return Ok(Verdict::Hold);
        }
        Ok(match self.calls.contains_key(&index) {
            true => Verdict::EditArguments,
            false => Verdict::Keep,
        })
    }

    fn whole(&mut self, node: &mut Node) -> Outcome<bool> {
        super::discovery::restore(node);
        Ok(true)
    }

    fn words(&mut self, at: Words, chunk: &mut String) -> Outcome<bool> {
        let Some(input) = self.calls.get_mut(&at.node) else {
            return Ok(false);
        };
        *chunk = input.read(std::mem::take(chunk));
        Ok(true)
    }

    fn rest(&mut self, at: Words, chunk: &mut String) -> Outcome<bool> {
        if let Some(input) = self.calls.remove(&at.node) {
            input.finish(chunk);
        }
        Ok(true)
    }
}

/// The free text of one call as it arrives.
struct Input {
    /// Absent for a call that already has free text.
    wrapper: Option<Wrapper>,
    patch: Option<PatchNormalizer>,
}

impl Input {
    fn read(&mut self, chunk: String) -> String {
        let text = match &mut self.wrapper {
            Some(wrapper) => wrapper.read(chunk),
            None => chunk,
        };
        self.correct(text)
    }

    fn correct(&mut self, text: String) -> String {
        match &mut self.patch {
            // Nobody reads the lines of a text that is on disk.
            Some(patch) if !payload::has_large_text(&text) => patch.push(&text),
            _ => text,
        }
    }

    fn finish(mut self, text: &mut String) {
        if let Some(wrapper) = self.wrapper.take() {
            text.push_str(&self.correct(wrapper.finish()));
        }
        if let Some(patch) = &mut self.patch {
            patch.finish(text);
        }
    }
}

/// Reads the text out of `{"input": "..."}` while it arrives.
#[derive(Default)]
struct Wrapper {
    /// The JSON text until the start of the input is there. Some models write another object, which
    /// only its end can tell apart.
    start: String,
    input: Option<JsonText>,
}

/// Other names that models give the input when it is a patch.
const PATCH_KEYS: [&str; 3] = ["patch", "command", "content"];

impl Wrapper {
    fn read(&mut self, chunk: String) -> String {
        let mut text = String::new();
        if let Some(input) = &mut self.input {
            input.read(&chunk, &mut text);
            return text;
        }
        self.start.push_str(&chunk);
        if !payload::has_large_text(&chunk)
            && let Some(start) = input_start(&self.start)
        {
            let mut input = JsonText::default();
            input.read(&self.start[start..], &mut text);
            self.input = Some(input);
        }
        text
    }

    /// What the input is when it did not start with the expected key.
    fn finish(self) -> String {
        if self.input.is_some() {
            return String::new();
        }
        match parse_tool_call_json(&self.start) {
            Ok(Value::Object(mut object)) => {
                if let Some(Value::String(input)) = object.remove("input") {
                    return input;
                }
                let patch = PATCH_KEYS.iter().find_map(|key| match object.remove(*key) {
                    Some(Value::String(text)) if text.contains("Begin Patch") => Some(text),
                    _ => None,
                });
                patch.unwrap_or(self.start)
            }
            Ok(Value::String(input)) => input,
            // The model was cut off before its input began.
            Err(_) if is_cut(&self.start) => String::new(),
            _ => self.start,
        }
    }
}

const START: [&str; 4] = ["{", "\"input\"", ":", "\""];

/// Where the text after `{"input": "` begins.
fn input_start(json: &str) -> Option<usize> {
    let rest = START.iter().try_fold(json, |rest, expected| {
        rest.trim_ascii_start().strip_prefix(expected)
    });
    rest.map(|rest| json.len() - rest.len())
}

/// Whether the text ends before the input begins.
fn is_cut(json: &str) -> bool {
    let mut rest = json;
    for expected in START {
        rest = rest.trim_ascii_start();
        match rest.strip_prefix(expected) {
            Some(after) => rest = after,
            None => return expected.starts_with(rest),
        }
    }
    false
}

/// Decodes the inside of a JSON string. It takes what models get wrong, such as a line break without
/// an escape, as it stands, because a part of the text may already be with the client.
#[derive(Default)]
struct JsonText {
    escape: Escape,
    /// The first half of a character that takes two escapes.
    high: Option<u16>,
    has_ended: bool,
}

#[derive(Default, Clone, Copy)]
enum Escape {
    #[default]
    None,
    Started,
    Unicode {
        value: u16,
        digits: u8,
    },
}

impl JsonText {
    fn read(&mut self, json: &str, text: &mut String) {
        for letter in json.chars() {
            if self.has_ended {
                return;
            }
            self.letter(letter, text);
        }
    }

    fn letter(&mut self, letter: char, text: &mut String) {
        match std::mem::take(&mut self.escape) {
            Escape::None => match letter {
                '\\' => self.escape = Escape::Started,
                '"' => {
                    self.has_ended = true;
                    self.push(None, text);
                }
                letter => self.push(Some(letter), text),
            },
            Escape::Started => match letter {
                'u' => {
                    self.escape = Escape::Unicode {
                        value: 0,
                        digits: 0,
                    }
                }
                'n' => self.push(Some('\n'), text),
                't' => self.push(Some('\t'), text),
                'r' => self.push(Some('\r'), text),
                'b' => self.push(Some('\u{8}'), text),
                'f' => self.push(Some('\u{c}'), text),
                '"' | '\\' | '/' => self.push(Some(letter), text),
                letter => {
                    self.push(Some('\\'), text);
                    self.push(Some(letter), text);
                }
            },
            Escape::Unicode { value, digits } => {
                let Some(digit) = letter.to_digit(16) else {
                    self.push(Some(char::REPLACEMENT_CHARACTER), text);
                    return self.letter(letter, text);
                };
                let value = (value << 4) | digit as u16;
                match digits {
                    3 => self.unit(value, text),
                    _ => {
                        self.escape = Escape::Unicode {
                            value,
                            digits: digits + 1,
                        }
                    }
                }
            }
        }
    }

    fn unit(&mut self, unit: u16, text: &mut String) {
        if let Some(high) = self.high.take_if(|_| (0xdc00..0xe000).contains(&unit)) {
            let pair = char::decode_utf16([high, unit]).next();
            let pair = pair.and_then(Result::ok);
            return self.push(pair, text);
        }
        if (0xd800..0xdc00).contains(&unit) {
            self.push(None, text);
            self.high = Some(unit);
            return;
        }
        let letter = char::from_u32(unit.into()).unwrap_or(char::REPLACEMENT_CHARACTER);
        self.push(Some(letter), text);
    }

    /// A first half that nothing completes is no character.
    fn push(&mut self, letter: Option<char>, text: &mut String) {
        if self.high.take().is_some() {
            text.push(char::REPLACEMENT_CHARACTER);
        }
        text.extend(letter);
    }
}
