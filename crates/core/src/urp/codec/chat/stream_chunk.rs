//! One chunk of a stream: what its events say, and the object around it.

use super::reasoning::{DETAILS, STATES, WORDS};
use super::response::{choice_layout, write_scores, write_usage};
use super::thoughts::{put_state, state_member, words_member};
use super::write::Scores;
use super::{Form, calls, errors, put_signature};
use crate::urp::{
    ApiError, Layout, Sealed, Slot, Spelling, ToolSyntax, Usage,
    codec::media::write_base64,
    codec::value::{Object, Put},
    tool_call_json::parse_tool_call_json,
};
use serde_json::{Map, Value, json};

/// The pieces of one chunk, by member. A piece names the node it belongs to, so that pieces of one
/// node in the same chunk come together.
#[derive(Default)]
pub(super) struct Chunk {
    pub role: bool,
    pub content: Vec<Piece>,
    pub refusal: Option<String>,
    /// Words of the thought that has no entry, or of every thought for a client.
    pub words: Option<String>,
    /// The same words for clients that read `reasoning_content`.
    pub copy: Option<String>,
    pub state: Option<String>,
    pub entries: Vec<(u32, Entry)>,
    pub images: Vec<Value>,
    pub audio: Object,
    pub calls: Vec<Call>,
    pub function_call: Object,
    pub annotations: Vec<Value>,
    pub scores: Scores,
    pub error: Option<ApiError>,
    pub usage: Option<Usage>,
}

/// A piece of the content.
#[derive(Default)]
pub(super) struct Piece {
    pub node: u32,
    /// A Mistral thought, which stands in the content.
    pub thought: bool,
    pub text: String,
    pub signature: Option<String>,
    /// A part that comes in one piece.
    pub whole: Option<Value>,
}

/// A piece of an entry of `reasoning_details`.
#[derive(Default)]
pub(super) struct Entry {
    pub id: Option<String>,
    /// Absent for an entry that keeps the number it came with.
    pub index: Option<u64>,
    pub summary: bool,
    pub words: Option<String>,
    pub sealed: Option<Sealed>,
    /// Its state is not complete yet and follows in a later chunk.
    pub waits: bool,
    /// The state replaces the words instead of signing them.
    pub encrypted: bool,
    pub format: Option<&'static str>,
    /// A provider call, which comes in one piece.
    pub whole: Option<Value>,
}

impl Entry {
    fn is_waiting(&self) -> bool {
        self.waits && self.sealed.is_none() && self.words.is_none()
    }
}

/// A piece of a tool call.
pub(super) struct Call {
    pub at: usize,
    pub syntax: ToolSyntax,
    /// The id and the name, which stand in the first piece only.
    pub start: Option<(Option<String>, String)>,
    pub arguments: Option<String>,
    pub signature: Option<String>,
}

impl Chunk {
    /// The piece of the content that takes more of its node.
    pub fn content(&mut self, node: u32, thought: bool) -> &mut Piece {
        let known = self.content.iter().position(|piece| piece.node == node);
        let at = known.unwrap_or_else(|| {
            self.content.push(Piece {
                node,
                thought,
                ..Piece::default()
            });
            self.content.len() - 1
        });
        &mut self.content[at]
    }

    /// The piece of an entry that takes more of its node.
    pub fn entry(&mut self, node: u32) -> &mut Entry {
        let known = self.entries.iter().position(|(owner, _)| *owner == node);
        let at = known.unwrap_or_else(|| {
            self.entries.push((node, Entry::default()));
            self.entries.len() - 1
        });
        &mut self.entries[at].1
    }

    pub fn call(&mut self, at: usize, syntax: ToolSyntax) -> &mut Call {
        let known = self.calls.iter().position(|call| call.at == at);
        let known = known.unwrap_or_else(|| {
            self.calls.push(Call {
                at,
                syntax,
                start: None,
                arguments: None,
                signature: None,
            });
            self.calls.len() - 1
        });
        &mut self.calls[known]
    }

    /// Writes the chunk into the frame that it came in. `None` for a frame that only exists because
    /// the gateway asked for the usage.
    pub fn fill(
        mut self,
        layout: Layout,
        form: &Form<'_>,
        wants_usage: bool,
        mut frame: Object,
    ) -> Option<Value> {
        let named = |key: &str| match layout.get(key) {
            Some(Slot::Raw(Value::String(name))) => !name.is_empty(),
            _ => false,
        };
        frame.retain(|key, _| named(key));
        let empty = Layout::default();
        let choice = choice_layout(&layout);
        let answered = matches!(layout.get("choices"), Some(Slot::List(list)) if !list.is_empty());
        if let Some(usage) = self.usage.take() {
            if answered || wants_usage || self.error.is_some() {
                write_usage(usage, &layout, &mut frame);
            } else if layout.get("moderation").is_none() {
                return None;
            }
        }
        let held = choice.unwrap_or(&empty);
        let in_choice = held.is_typed("error");
        if let Some(error) = self.error.take_if(|_| !in_choice) {
            // A finish reason can say it without any error object.
            let says = held.get("finish_reason") == Some(&Slot::Raw(errors::FINISH.into()));
            if layout.is_typed("error") || !says {
                frame.put("error", errors::write(error));
            }
        }
        let key = if held.is_typed("message") {
            "message"
        } else {
            "delta"
        };
        let scores = std::mem::take(&mut self.scores);
        let error = self.error.take();
        let waits = self.entries.iter().any(|(_, entry)| entry.is_waiting());
        let delta = self.write(held.nested(key).unwrap_or(&empty), form);
        if choice.is_some() || !delta.is_empty() {
            let mut typed = Map::new();
            if held.is_typed(key) || !delta.is_empty() {
                typed.put(key, delta);
            }
            typed.put_some("error", error.map(errors::write));
            write_scores(scores, true, &mut typed);
            frame.put("choices", vec![Value::Object(typed)]);
        }
        let has_delta = held.is_typed("delta");
        let mut frame = layout.fill(frame);
        if waits
            && let Some(Value::Object(delta)) = frame
                .get_mut("choices")
                .and_then(|choices| choices.get_mut(0)?.get_mut(key))
        {
            drop_waiting(delta);
        }
        // Clients read the delta of every choice, also when a rule left nothing of it.
        if let Some(Value::Object(choice)) = frame
            .get_mut("choices")
            .and_then(|choices| choices.get_mut(0))
            && has_delta
        {
            choice
                .entry("delta")
                .or_insert_with(|| Value::Object(Map::new()));
        }
        Some(Value::Object(frame))
    }

    /// Writes the delta. The layout is empty for pieces of another protocol.
    pub fn write(self, layout: &Layout, form: &Form<'_>) -> Object {
        let native = !layout.is_empty();
        let mut delta = Map::new();
        if self.role {
            delta.put("role", "assistant");
            delta.put("content", "");
            delta.put("refusal", Value::Null);
        }
        let list = layout
            .get("content")
            .is_some_and(|slot| matches!(slot, Slot::List(_)));
        delta.extend(write_content(self.content, list).map(|value| ("content".to_owned(), value)));
        delta.put_some("refusal", self.refusal);
        let entry_words: Vec<&str> = self
            .entries
            .iter()
            .filter_map(|(_, entry)| entry.words.as_deref())
            .collect();
        for key in WORDS {
            let value = match layout.get(key) {
                Some(Slot::Typed(Spelling::Token(separator))) => {
                    (!entry_words.is_empty()).then(|| entry_words.join(separator))
                }
                Some(Slot::Typed(_)) => self.words.clone(),
                _ => None,
            };
            delta.put_some(key, value);
        }
        let taken = WORDS.into_iter().any(|key| layout.is_typed(key));
        if let Some(words) = self.words.filter(|_| !taken) {
            delta.put(form.words.unwrap_or(WORDS[0]), words);
        }
        if let Some(copy) = self.copy
            && !delta.contains_key(WORDS[1])
        {
            delta.put(WORDS[1], copy);
        }
        let state = STATES.into_iter().find(|key| layout.is_typed(key));
        delta.put_some(state.unwrap_or(STATES[0]), self.state);
        if !self.entries.is_empty() {
            let slots = slots(layout, DETAILS, self.entries.len());
            let entries = self.entries.into_iter().enumerate();
            let entries = entries.map(|(at, (_, entry))| match entry.is_waiting() {
                true => Value::Null,
                false => write_entry(entry, slots.get(at).copied(), form),
            });
            delta.put(DETAILS, entries.collect::<Vec<_>>());
            if !native {
                drop_waiting(&mut delta);
            }
        }
        if !self.images.is_empty() {
            delta.put("images", self.images);
        }
        if !self.audio.is_empty() {
            let mut audio = self.audio;
            let spelling = layout
                .nested("audio")
                .and_then(|held| held.spelling("data"));
            if let Some(Value::String(data)) = audio.get_mut("data") {
                *data = write_base64(std::mem::take(data), spelling);
            }
            delta.put("audio", audio);
        }
        if !self.calls.is_empty() {
            let slots = slots(layout, calls::CALLS, self.calls.len());
            let calls = self.calls.into_iter().enumerate();
            let calls = calls.map(|(at, call)| write_call(call, slots.get(at).copied(), native));
            delta.put(calls::CALLS, calls.collect::<Vec<_>>());
        }
        if !self.function_call.is_empty() {
            delta.put("function_call", self.function_call);
        }
        if !self.annotations.is_empty() {
            delta.put("annotations", self.annotations);
        }
        delta
    }
}

/// Leaves out the entries without anything to say. They hold their places until the layout has given
/// the other ones their unknown members.
fn drop_waiting(delta: &mut Object) {
    if let Some(Value::Array(entries)) = delta.get_mut(DETAILS) {
        entries.retain(|entry| !entry.is_null());
        if entries.is_empty() {
            delta.shift_remove(DETAILS);
        }
    }
}

/// The layouts of a list, unless a rule added or removed elements.
fn slots<'a>(layout: &'a Layout, key: &str, count: usize) -> Vec<&'a Layout> {
    let Some(Slot::List(slots)) = layout.get(key) else {
        return Vec::new();
    };
    let slots = slots.iter().filter_map(|slot| match slot {
        Slot::Object(layout) => Some(layout),
        _ => None,
    });
    let slots: Vec<&Layout> = slots.collect();
    if slots.len() == count {
        slots
    } else {
        Vec::new()
    }
}

fn write_content(content: Vec<Piece>, list: bool) -> Option<Value> {
    if content.is_empty() {
        return None;
    }
    let plain = |piece: &Piece| !piece.thought && piece.whole.is_none();
    if !list && content.iter().all(plain) {
        let texts = content.into_iter().map(|piece| piece.text);
        return Some(Value::String(texts.collect()));
    }
    let parts = content.into_iter().map(|piece| {
        let Piece {
            node: _,
            thought,
            text,
            signature,
            whole,
        } = piece;
        match whole {
            Some(whole) => whole,
            None if !thought => json!({"type": "text", "text": text}),
            None => {
                let mut part = Map::new();
                part.put("type", "thinking");
                part.put("thinking", json!([{"type": "text", "text": text}]));
                part.put_some("signature", signature);
                Value::Object(part)
            }
        }
    });
    Some(Value::Array(parts.collect()))
}

fn write_entry(entry: Entry, layout: Option<&Layout>, form: &Form<'_>) -> Value {
    let Entry {
        id,
        index,
        summary,
        words,
        sealed,
        waits: _,
        encrypted,
        format,
        whole,
    } = entry;
    if let Some(whole) = whole {
        return whole;
    }
    let (kind, words_key) = words_member(summary);
    let (state_kind, state_key) = state_member(!encrypted);
    let mut object = Map::new();
    let kind = if encrypted { state_kind } else { kind };
    object.put("type", kind);
    object.put_some("id", id);
    object.put_some("index", index);
    object.put_some("format", format);
    object.put_some(words_key, words);
    if let Some(sealed) = sealed {
        let native = layout.and_then(|layout| layout.token("format", |_| true));
        put_state(sealed, state_key, native, form, &mut object);
    }
    Value::Object(object)
}

fn write_call(call: Call, layout: Option<&Layout>, native: bool) -> Value {
    let Call {
        at,
        syntax,
        start,
        arguments,
        signature,
    } = call;
    let (member, key) = calls::members(syntax);
    let mut object = Map::new();
    let mut body = Map::new();
    object.put("index", at);
    let arguments = match &start {
        // Clients add up the pieces and need a text to start from.
        Some(_) if !native => Some(arguments.unwrap_or_default()),
        _ => arguments,
    };
    if let Some((id, name)) = start {
        object.put_some("id", crate::urp::codec::adapt::client_call_id(id, native));
        if layout.is_none_or(|layout| layout.is_typed("type")) {
            object.put("type", member);
        }
        body.put("name", name);
    }
    let parsed = layout
        .and_then(|layout| layout.nested(member)?.nested(key))
        .and_then(|_| parse_tool_call_json(arguments.as_deref()?).ok());
    match parsed {
        Some(parsed) => body.put(key, parsed),
        None => body.put_some(key, arguments),
    }
    if !body.is_empty() {
        object.put(member, body);
    }
    if let Some(signature) = &signature {
        put_signature(signature, &mut object);
    }
    Value::Object(object)
}
