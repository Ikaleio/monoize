//! Members of a reply that only the operator knows.
//!
//! An unusual upstream can have its reasoning anywhere. The operator names the paths, and this moves
//! what stands there to the members that the decoder reads.

use super::reasoning::{DETAILS, STATES, WORDS};
use super::thoughts::ENCRYPTED;
use super::{EXTRA, calls};
use crate::urp::{
    capabilities::{ChatWirePath, ChatWirePaths, ResolvedModelCapabilities},
    codec::value::{Object, Put},
};
use serde_json::{Value, json};

pub struct NamedPaths(ChatWirePaths);

impl NamedPaths {
    /// `None` when the operator named no path for this model.
    pub fn of(capabilities: &ResolvedModelCapabilities) -> Option<Self> {
        capabilities.chat_wire_paths().map(Self)
    }

    /// Prepares a response, or one frame of a stream, for its decoder.
    pub fn apply(&self, body: &mut Value) {
        let choices = body.get_mut("choices").and_then(Value::as_array_mut);
        for choice in choices.into_iter().flatten() {
            for key in ["message", "delta"] {
                if let Some(Value::Object(message)) = choice.get_mut(key) {
                    self.move_reasoning(message);
                    self.move_signatures(message);
                }
            }
        }
    }

    fn move_reasoning(&self, message: &mut Object) {
        let ChatWirePaths {
            content,
            summary,
            encrypted,
            tool_signature: _,
        } = &self.0;
        let mut take = |path: &Option<ChatWirePath>| {
            let path = path.as_ref();
            path.map(|path| path.take_text(message))
        };
        let (words, synopsis, state) = (take(content), take(summary), take(encrypted));
        // A named path replaces the usual members, which may repeat the same thought.
        let replaced = [
            (words.is_some(), &WORDS[..], &["text"][..]),
            (synopsis.is_some(), &[], &["summary"]),
            (state.is_some(), &STATES, &["data", "signature"]),
        ];
        for (_, members, inner) in replaced.into_iter().filter(|(named, ..)| *named) {
            for key in members {
                message.shift_remove(*key);
            }
            if let Some(Value::Array(entries)) = message.get_mut(DETAILS) {
                entries.retain_mut(|entry| !empties(entry, inner));
            }
        }
        let (mut words, mut state) = (words.flatten(), state.flatten());
        let mut entries = Vec::new();
        // Only an entry can say that its words are a summary. The state then stands next to it.
        if let Some(synopsis) = synopsis {
            if let Some(synopsis) = synopsis {
                let text = words.as_deref();
                entries.extend(text.map(|text| json!({"type": "reasoning.text", "text": text})));
                entries.push(json!({"type": "reasoning.summary", "summary": synopsis}));
                words = Some(match words {
                    Some(text) => format!("{text}\n\n{synopsis}"),
                    None => synopsis,
                });
            }
            let state = state.take();
            entries.extend(state.map(|state| json!({"type": ENCRYPTED, "data": state})));
        }
        message.put_some(WORDS[0], words);
        message.put_some(STATES[0], state);
        if entries.is_empty() {
            return;
        }
        match message.get_mut(DETAILS) {
            Some(Value::Array(held)) => held.append(&mut entries),
            _ => message.put(DETAILS, entries),
        }
    }

    fn move_signatures(&self, message: &mut Object) {
        let Some(path) = &self.0.tool_signature else {
            return;
        };
        let calls = message.get_mut(calls::CALLS).and_then(Value::as_array_mut);
        for call in calls.into_iter().flatten() {
            if let Value::Object(call) = call
                && let Some(signature) = path.take_text(call)
                && let Value::Object(extra) = call.entry(EXTRA).or_insert_with(|| json!({}))
            {
                extra.put("google", json!({"thought_signature": signature}));
            }
        }
    }
}

/// Removes members of an entry. Returns whether nothing of the thought is left in it.
fn empties(entry: &mut Value, members: &[&str]) -> bool {
    let Value::Object(entry) = entry else {
        return false;
    };
    let before = entry.len();
    entry.retain(|key, _| !members.contains(&key.as_str()));
    let held = ["text", "summary", "data", "signature"];
    entry.len() < before && !held.iter().any(|key| entry.contains_key(*key))
}
