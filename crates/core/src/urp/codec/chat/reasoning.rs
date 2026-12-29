//! Thoughts, which every vendor puts into members of its own.
//!
//! - `reasoning` or `reasoning_content` holds the words, and `reasoning_opaque` or
//!   `encrypted_content` the state.
//! - `reasoning_details` is a list with words and state. The words often stand in `reasoning` too,
//!   and that copy is no node.

use super::{ORIGIN, builtin_tool};
use crate::urp::{
    BuiltinCall, Executor, Kind, Node, Protocol, Reader, Reasoning, ReasoningText, Role, Sealed,
    Slot, Spelling,
    codec::value::{filled, sealed, string, token},
};
use serde_json::Value;

pub(super) const WORDS: [&str; 2] = ["reasoning", "reasoning_content"];
pub(super) const STATES: [&str; 2] = ["reasoning_opaque", "encrypted_content"];
pub(super) const DETAILS: &str = "reasoning_details";

/// What may stand between two entries where a member repeats the words of all of them.
const SEPARATORS: [&str; 3] = ["", "\n\n", "\n"];

/// The provider behind a format name of an aggregator, with the name to write.
const FORMATS: [(Protocol, &str, &str); 3] = [
    (
        Protocol::Messages,
        "anthropic-claude",
        "anthropic-claude-v1",
    ),
    (
        Protocol::Responses,
        "openai-responses",
        "openai-responses-v1",
    ),
    (Protocol::Gemini, "google-gemini", "google-gemini-v1"),
];

pub(super) fn issuer(format: &str) -> Protocol {
    FORMATS
        .iter()
        .find_map(|(issuer, prefix, _)| format.starts_with(prefix).then_some(*issuer))
        .unwrap_or(ORIGIN)
}

pub(super) fn format_of(issuer: Protocol) -> Option<&'static str> {
    FORMATS
        .iter()
        .find_map(|(known, _, name)| (*known == issuer).then_some(*name))
}

/// Reads the thoughts of a complete message.
pub(super) fn read(reader: &mut Reader) -> Vec<Node> {
    let mut nodes = read_details(reader);
    let entries: Vec<&str> = nodes.iter().filter_map(words).collect();
    if !entries.is_empty() {
        take_copies(reader, &entries);
        return nodes;
    }
    let words = read_words(reader);
    let state = STATES
        .into_iter()
        .find_map(|key| reader.take(key, sealed(ORIGIN)));
    if words.is_none() && state.is_none() {
        return nodes;
    }
    if let Some(Kind::Reasoning(entry)) = nodes.first_mut().map(|node| &mut node.kind) {
        entry.continues = !entry.redacted && state.is_none();
    }
    let thought = Reasoning {
        text: words.map(plain).into_iter().collect(),
        sealed: state,
        ..Reasoning::default()
    };
    nodes.insert(0, Node::new(Role::Assistant, Kind::Reasoning(thought)));
    nodes
}

/// Takes the members that repeat the words of all entries.
pub(super) fn take_copies(reader: &mut Reader, entries: &[&str]) {
    let copies = SEPARATORS.map(|separator| (separator, entries.join(separator)));
    for key in WORDS {
        let _ = reader.take_spelled(key, |value| {
            let copy = copies.iter().find(|(_, words)| value == words.as_str());
            match copy {
                Some((separator, _)) => Ok(((), Spelling::Token((*separator).to_owned()))),
                None => Err(value),
            }
        });
    }
}

pub(super) fn plain(text: String) -> ReasoningText {
    ReasoningText { text, native: None }
}

/// The words of one entry.
pub(super) fn words(node: &Node) -> Option<&str> {
    match &node.kind {
        Kind::Reasoning(thought) => thought.summary.first().or(thought.text.first()),
        _ => None,
    }
    .map(|part| part.text.as_str())
}

/// Reads the first member that has words, or else one that is empty. The same words in the other
/// member are a copy.
pub(super) fn read_words(reader: &mut Reader) -> Option<String> {
    let found = |reader: &Reader, empty: bool| {
        WORDS.into_iter().find(|key| {
            let text = reader.peek(key).and_then(Value::as_str);
            text.is_some_and(|text| empty || !text.is_empty())
        })
    };
    let key = found(reader, false).or_else(|| found(reader, true))?;
    let words = reader.take(key, string)?;
    for other in WORDS.into_iter().filter(|other| *other != key) {
        let _ = reader.take(other, |value| match value == words.as_str() {
            true => Ok(()),
            false => Err(value),
        });
    }
    Some(words)
}

fn read_details(reader: &mut Reader) -> Vec<Node> {
    let filled = reader
        .peek(DETAILS)
        .and_then(Value::as_array)
        .is_some_and(|entries| !entries.is_empty());
    if !filled {
        return Vec::new();
    }
    let nodes = reader.list(DETAILS, |value| {
        read_detail(value).map(|node| (node, Slot::Typed(Spelling::Plain)))
    });
    let mut nodes = nodes.unwrap_or_default();
    mark_continuations(&mut nodes);
    nodes
}

/// Reads one entry. An unknown type comes back unchanged.
pub(super) fn read_detail(value: Value) -> Result<Node, Value> {
    let Value::Object(object) = value else {
        return Err(value);
    };
    let mut reader = Reader::new(object);
    let Some(kind) = detail_kind(&mut reader) else {
        return Err(reader.into_object().map_or(Value::Null, Value::Object));
    };
    let _ = reader.take_spelled("type", token);
    let id = reader.take("id", filled);
    let mut node = Node::new(Role::Assistant, kind).with_native(ORIGIN, reader.finish());
    node.id = id;
    Ok(node)
}

/// `None` leaves the reader untouched.
fn detail_kind(reader: &mut Reader) -> Option<Kind> {
    let parts = |text: Option<String>| text.map(plain).into_iter().collect();
    Some(match reader.peek("type")?.as_str()? {
        "reasoning.text" => {
            let text = reader.take("text", string);
            Kind::Reasoning(Reasoning {
                text: parts(text),
                sealed: read_state("signature", reader),
                ..Reasoning::default()
            })
        }
        "reasoning.summary" => {
            let summary = reader.take("summary", string);
            Kind::Reasoning(Reasoning {
                summary: parts(summary),
                ..Reasoning::default()
            })
        }
        "reasoning.encrypted" => {
            let sealed = read_state("data", reader);
            // Anthropic encrypts a thought only to withhold it.
            let redacted = sealed
                .as_ref()
                .is_some_and(|sealed| sealed.origin == Protocol::Messages);
            Kind::Reasoning(Reasoning {
                sealed,
                redacted,
                ..Reasoning::default()
            })
        }
        "reasoning.server_tool_call" => {
            let tool = reader.take_spelled("tool_name", token)?;
            let tool = builtin_tool(&tool);
            let mut arguments = reader.take("arguments", string);
            let mut search = None;
            if tool == crate::urp::BuiltinTool::WebSearch
                && let Some(text) = arguments.as_deref()
                && let Some((words, rest)) = crate::urp::codec::search::split_query(text)
            {
                arguments = rest;
                search = Some(crate::urp::codec::search::query(
                    words,
                    crate::urp::ToolStatus::Completed,
                ));
            }
            Kind::BuiltinCall(BuiltinCall {
                tool,
                search,
                executor: Executor::Provider,
                call_id: reader.take("tool_call_id", filled),
                name: None,
                server: None,
                arguments,
                is_error: false,
                caller: None,
            })
        }
        _ => return None,
    })
}

/// Reads the state in `key`. The `format` next to it names the issuer.
fn read_state(key: &str, reader: &mut Reader) -> Option<Sealed> {
    let mut state = reader.take(key, sealed(ORIGIN))?;
    state.signs_text = key == "signature";
    let format = reader.take_spelled("format", token);
    // An envelope of this gateway names the issuer itself.
    if state.origin == ORIGIN && state.model.is_none() {
        state.origin = format.as_deref().map_or(ORIGIN, issuer);
        state.format = format.filter(|_| state.origin == ORIGIN);
    }
    Some(state)
}

fn mark_continuations(nodes: &mut [Node]) {
    let mut chain = Chain::default();
    for node in nodes {
        chain.push(node);
    }
}

/// Decides whether an entry goes on with the thought before it. It does when both name the same
/// id, or when it adds what that thought still lacks.
#[derive(Debug, Default)]
pub(super) struct Chain {
    /// The thought so far. Absent when nothing can go on with it.
    open: Option<Open>,
}

#[derive(Debug)]
struct Open {
    id: Option<String>,
    shown: bool,
    signed: bool,
}

impl Chain {
    /// The chain after a thought from another member that has words only.
    pub fn after_words() -> Self {
        Self {
            open: Some(Open {
                id: None,
                shown: true,
                signed: false,
            }),
        }
    }

    pub fn sign(&mut self) {
        if let Some(open) = &mut self.open {
            open.signed = true;
        }
    }

    pub fn push(&mut self, node: &mut Node) {
        let Kind::Reasoning(thought) = &mut node.kind else {
            self.open = None;
            return;
        };
        let shows = !thought.text.is_empty() || !thought.summary.is_empty();
        let signs = thought.sealed.is_some();
        let continues = self.open.as_ref().is_some_and(|open| {
            let adds = !(open.shown && shows) && !(open.signed && signs);
            match (&open.id, &node.id) {
                (Some(before), Some(id)) => before == id,
                _ => adds && !(open.shown && open.signed),
            }
        });
        if thought.redacted {
            self.open = None;
            return;
        }
        thought.continues = continues;
        if !continues {
            self.open = None;
        }
        let open = self.open.get_or_insert(Open {
            id: None,
            shown: false,
            signed: false,
        });
        open.id = open.id.take().or_else(|| node.id.clone());
        open.shown |= shows;
        open.signed |= signs;
    }
}
