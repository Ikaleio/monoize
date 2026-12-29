//! Writes thoughts into the members that the reader of a message knows.
//!
//! A thought of this protocol goes back where it was. Any other one becomes the words member of the
//! reader, and entries of `reasoning_details` for its state.

use super::reasoning::{DETAILS, STATES, WORDS, format_of, issuer};
use super::{Form, ORIGIN, builtin_tool};
use crate::urp::{
    BuiltinCall, Kind, Layout, Losses, Node, Owner, Protocol, Reasoning, ReasoningText, Sealed,
    Slot, Spelling,
    capabilities::ResolvedModelCapabilities,
    codec::seal,
    codec::value::{Object, Put},
    tool_call_json::{parse_tool_call_json, serialize_tool_call_json},
};
use serde_json::{Map, Value};

const TEXT: &str = "reasoning.text";
const SUMMARY: &str = "reasoning.summary";
pub(super) const ENCRYPTED: &str = "reasoning.encrypted";

/// The thoughts of one message, by member.
#[derive(Default)]
struct Members {
    /// Words that only the words member has.
    words: Vec<String>,
    /// Words that an entry already has.
    copies: Vec<String>,
    /// Words that `reasoning_content` repeats, see [`Form::copies`].
    repeats: Vec<String>,
    state: Option<String>,
    entries: Vec<Value>,
}

/// Writes the thoughts of a message with this layout.
pub(super) fn write(
    mut nodes: Vec<Node>,
    layout: &Layout,
    form: &Form<'_>,
    object: &mut Object,
    losses: &mut Losses,
) {
    if let Some(capabilities) = form.capabilities {
        write_mapped(&mut nodes, capabilities, object);
    }
    if form.hides && layout.is_empty() {
        return;
    }
    let Some(default) = form.words else {
        for _ in nodes {
            losses.add(Owner::Node, None, "reasoning");
        }
        return;
    };
    let used: Vec<&str> = WORDS
        .into_iter()
        .filter(|key| form.details && layout.is_typed(key))
        .collect();
    let mut members = Members::default();
    for node in nodes {
        members.add(node, layout, form, !used.is_empty(), losses);
    }
    let Members {
        words,
        copies,
        repeats,
        state,
        entries,
    } = members;
    let native = !layout.is_empty() && (!used.is_empty() || layout.is_typed(DETAILS));
    if native && words.is_empty() {
        for key in &used {
            let separator = match layout.get(key) {
                Some(Slot::Typed(Spelling::Token(separator))) => separator,
                _ => "",
            };
            if !copies.is_empty() {
                object.put(key, copies.join(separator));
            }
        }
    } else if !words.is_empty() {
        let words = words.join(if form.is_client() { "\n\n" } else { "" });
        if let [_, second] = used.as_slice() {
            object.put(second, words.as_str());
        }
        object.put(used.first().unwrap_or(&default), words);
    } else if form.is_client() && !copies.is_empty() {
        object.put(default, copies.join("\n\n"));
    }
    if !repeats.is_empty() && !object.contains_key(WORDS[1]) {
        object.put(WORDS[1], repeats.join("\n\n"));
    }
    let key = STATES.into_iter().find(|key| layout.is_typed(key));
    object.put_some(key.unwrap_or(STATES[0]), state);
    if !entries.is_empty() {
        object.put(DETAILS, entries);
    }
}

impl Members {
    fn add(
        &mut self,
        mut node: Node,
        message: &Layout,
        form: &Form<'_>,
        copied: bool,
        losses: &mut Losses,
    ) {
        let own = node.layout(ORIGIN).is_some();
        let origin = node.native.as_ref().map(|native| native.origin());
        let layout = node.take_layout(ORIGIN);
        let id = node.id;
        let reasoning = match node.kind {
            Kind::Reasoning(reasoning) => reasoning,
            Kind::BuiltinCall(call) if form.details => {
                self.entries.push(server_call(call, id, layout));
                return;
            }
            _ => {
                losses.add(Owner::Node, None, "reasoning_details");
                return;
            }
        };
        if form.copies(!reasoning.summary.is_empty()) {
            let parts = match reasoning.text.is_empty() {
                true => &reasoning.summary,
                false => &reasoning.text,
            };
            self.repeats
                .extend(parts.iter().map(|part| part.text.clone()));
        }
        if own && form.details {
            if copied {
                let parts = reasoning.summary.first().or(reasoning.text.first());
                self.copies.extend(parts.map(|part| part.text.clone()));
            }
            self.entries
                .extend(own_entry(reasoning, id, layout, form, losses));
            return;
        }
        let Reasoning {
            text,
            summary,
            sealed,
            // The choice has them.
            logprobs: _,
            redacted,
            summary_is_thinking,
            continues: _,
        } = reasoning;
        let summarized = !summary.is_empty() && !summary_is_thinking;
        let words = joined(if text.is_empty() { summary } else { text })
            .filter(|words| !words.is_empty() || !message.is_empty());
        let Some(sealed) = sealed else {
            let known = summarized && origin == Some(Protocol::Responses);
            match words {
                // A summary is not the thought itself, and only an entry can say so.
                Some(words) if known && form.is_client() && form.details => {
                    let mut entry = self.entry(SUMMARY, id);
                    entry.put_some("format", format_of(Protocol::Responses));
                    entry.put("summary", words.as_str());
                    self.entries.push(Value::Object(entry));
                    self.copies.push(words);
                }
                words => self.words.extend(words),
            }
            return;
        };
        if !form.details && !form.is_client() {
            losses.add(Owner::Node, None, "reasoning.sealed");
            self.words.extend(words);
            return;
        }
        if sealed.origin == ORIGIN && STATES.iter().any(|key| message.is_typed(key)) {
            self.state = if form.is_client() {
                seal::close(sealed, ORIGIN, form.issuer)
            } else {
                Some(sealed.value)
            };
            self.words.extend(words);
            return;
        }
        // A signature proves the words next to it. Any other state replaces them.
        let signs = sealed.signs_text || (sealed.origin == Protocol::Messages && !redacted);
        let mut state = match signs {
            true => self.entry(TEXT, id),
            false => self.entry(ENCRYPTED, id),
        };
        if let Some(words) = words {
            let kind = if summarized { SUMMARY } else { TEXT };
            if !form.details {
                self.words.push(words);
            } else {
                if form.is_client() {
                    self.copies.push(words.clone());
                }
                if signs {
                    state.put("text", words);
                } else {
                    let mut entry = self.entry(kind, None);
                    entry.put_some("format", format_of(sealed.origin));
                    entry.put(if summarized { "summary" } else { "text" }, words);
                    self.entries.push(Value::Object(entry));
                    state.put("index", self.entries.len() as u64);
                }
            }
        }
        put_state(
            sealed,
            if signs { "signature" } else { "data" },
            None,
            form,
            &mut state,
        );
        self.entries.push(Value::Object(state));
    }

    fn entry(&self, kind: &str, id: Option<String>) -> Object {
        entry(kind, self.entries.len() as u64, id)
    }
}

/// An entry of `reasoning_details` without its content.
pub(super) fn entry(kind: &str, index: u64, id: Option<String>) -> Object {
    let mut entry = Map::new();
    entry.put("type", kind);
    entry.put("index", index);
    entry.put_some("id", id);
    entry
}

/// The entry type and member for the words of a thought.
pub(super) fn words_member(summary: bool) -> (&'static str, &'static str) {
    match summary {
        true => (SUMMARY, "summary"),
        false => (TEXT, "text"),
    }
}

/// The entry type and member for state that `signs` the words of a thought, or replaces them.
pub(super) fn state_member(signs: bool) -> (&'static str, &'static str) {
    match signs {
        true => (TEXT, "signature"),
        false => (ENCRYPTED, "data"),
    }
}

/// Writes state and the format name that tells its issuer. An upstream gets the state as its issuer
/// made it. A client gets an envelope when no format name fits.
pub(super) fn put_state(
    sealed: Sealed,
    key: &str,
    native: Option<&str>,
    form: &Form<'_>,
    entry: &mut Object,
) {
    let format = sealed
        .format
        .clone()
        .or_else(|| format_of(sealed.origin).map(str::to_owned));
    let format = native.map(str::to_owned).or(format);
    let named = sealed.model.is_none() && (sealed.origin == ORIGIN || format.is_some());
    if named || !form.is_client() {
        entry.put_some("format", format);
        entry.put(key, sealed.value);
    } else {
        entry.put_some(key, seal::close(sealed, ORIGIN, form.issuer));
    }
}

/// Writes an entry that this protocol wrote. `None` when a transform emptied it.
fn own_entry(
    reasoning: Reasoning,
    id: Option<String>,
    layout: Layout,
    form: &Form<'_>,
    losses: &mut Losses,
) -> Option<Value> {
    let Reasoning {
        text,
        summary,
        sealed,
        logprobs: _,
        redacted,
        summary_is_thinking: _,
        continues: _,
    } = reasoning;
    let encrypted = redacted || layout.is_typed("data");
    let summarized = !summary.is_empty();
    let kind = match (encrypted, summarized) {
        (true, false) => ENCRYPTED,
        (_, summarized) => words_member(summarized).0,
    };
    if encrypted && sealed.is_none() && !summarized && text.is_empty() {
        return None;
    }
    let mut object = Map::new();
    object.put("type", kind);
    object.put_some("id", id);
    object.put_some("text", joined(text));
    object.put_some("summary", joined(summary));
    if let Some(sealed) = sealed {
        let fits = |name: &str| {
            issuer(name) == sealed.origin
                && sealed.format.as_deref().is_none_or(|format| format == name)
        };
        let native = layout.token("format", fits).map(str::to_owned);
        let (_, key) = state_member(kind != ENCRYPTED);
        if summarized {
            // Such an entry has no member for state.
            losses.add(Owner::Node, None, "reasoning.sealed");
        } else {
            put_state(sealed, key, native.as_deref(), form, &mut object);
        }
    }
    Some(Value::Object(layout.fill(object)))
}

pub(super) fn server_call(call: BuiltinCall, id: Option<String>, layout: Layout) -> Value {
    let BuiltinCall {
        tool,
        search,
        // Only the provider runs these, and it reports nothing else about them.
        executor: _,
        call_id,
        name: _,
        server: _,
        arguments,
        is_error: _,
        caller: _,
    } = call;
    let mut object = Map::new();
    object.put("type", "reasoning.server_tool_call");
    let name = layout.token("tool_name", |name| builtin_tool(name) == tool);
    object.put("tool_name", name.unwrap_or(tool.as_str()));
    object.put_some("tool_call_id", call_id);
    if let Some(crate::urp::SearchAction::Search { query, .. }) =
        search.and_then(|search| search.action)
    {
        let mut input = Map::new();
        input.put_some("query", query);
        let extra = arguments.and_then(|text| parse_tool_call_json(&text).ok());
        if let Some(Value::Object(extra)) = extra {
            input.extend(extra);
        }
        let arguments = serialize_tool_call_json(&Value::Object(input)).ok();
        object.put_some("arguments", arguments);
    } else {
        object.put_some("arguments", arguments);
    }
    object.put_some("id", id);
    Value::Object(layout.fill(object))
}

fn joined(parts: Vec<ReasoningText>) -> Option<String> {
    let mut parts = parts.into_iter().map(|part| part.text);
    let mut words = parts.next()?;
    for part in parts {
        words.push_str("\n\n");
        words.push_str(&part);
    }
    Some(words)
}

/// Moves words and state into the members that the operator named for this model, and removes the
/// thoughts that this leaves empty.
fn write_mapped(
    nodes: &mut Vec<Node>,
    capabilities: &ResolvedModelCapabilities,
    object: &mut Object,
) {
    let Some(paths) = capabilities.chat_wire_paths() else {
        return;
    };
    let (mut text, mut summary, mut state) = (Vec::new(), Vec::new(), None);
    nodes.retain_mut(|node| {
        let Kind::Reasoning(reasoning) = &mut node.kind else {
            return true;
        };
        if paths.content.is_some() {
            text.append(&mut reasoning.text);
        }
        if paths.summary.is_some() {
            summary.append(&mut reasoning.summary);
        }
        if paths.encrypted.is_some() && state.is_none() {
            state = reasoning.sealed.take();
        }
        !reasoning.text.is_empty() || !reasoning.summary.is_empty() || reasoning.sealed.is_some()
    });
    for (path, value) in [
        (&paths.content, joined(text)),
        (&paths.summary, joined(summary)),
        (&paths.encrypted, state.map(|state| state.value)),
    ] {
        if let (Some(path), Some(value)) = (path, value) {
            path.write(object, Value::String(value));
        }
    }
}
