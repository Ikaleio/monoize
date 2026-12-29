//! Puts the pieces of an answer together, with the same decoders that the gateway uses.

use super::{Codec, Frame};
use monoize_core::handlers::{decode_response, stream_decoder};
use monoize_core::urp::{Delta, EventKind, FinishReason, Kind, Node, StreamEvent};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Default)]
struct Answer {
    text: String,
    reasoning: String,
    calls: BTreeMap<u32, (String, String)>,
    finish: Option<FinishReason>,
}

pub(super) fn answer(codec: Codec, frames: &[Frame], is_body: bool) -> Option<Value> {
    let mut answer = Answer::default();
    match frames {
        [frame] if is_body && frame.data.is_object() => {
            let response = decode_response(codec.0, frame.data.clone()).ok()?;
            answer.finish = response.end.finish;
            answer.set(response.output.nodes.iter().map(|node| &**node));
        }
        _ => {
            let mut decoder = stream_decoder(codec.0);
            for frame in frames {
                // Gemini can stream one array instead of frames.
                let parts = match &frame.data {
                    Value::Array(parts) => parts.as_slice(),
                    data => std::slice::from_ref(data),
                };
                for part in parts.iter().filter(|part| part.is_object()) {
                    let events = decoder.push(frame.event.as_deref(), part.clone());
                    answer.hear(events);
                }
            }
            answer.hear(decoder.finish());
        }
    }
    let is_empty = answer.text.is_empty()
        && answer.reasoning.is_empty()
        && answer.calls.is_empty()
        && answer.finish.is_none();
    (!is_empty).then(|| answer.show())
}

impl Answer {
    /// Also keeps what a stream said before it broke.
    fn hear(&mut self, events: Vec<StreamEvent>) {
        for event in events {
            match event.kind {
                EventKind::NodeStart { index, node } => self.add(index, &node),
                EventKind::NodeDelta { index, delta } => match delta {
                    Delta::Text { text, .. } => self.text.push_str(&text),
                    Delta::Reasoning { text, .. } => self.reasoning.push_str(&text),
                    Delta::Arguments { text } => {
                        if let Some((_, arguments)) = self.calls.get_mut(&index) {
                            arguments.push_str(&text);
                        }
                    }
                    _ => {}
                },
                EventKind::Done { output, end, .. } => {
                    self.finish = end.finish;
                    self.set(output.iter().map(|entry| &entry.node));
                }
                _ => {}
            }
        }
    }

    fn set<'a>(&mut self, nodes: impl Iterator<Item = &'a Node>) {
        self.text.clear();
        self.reasoning.clear();
        self.calls.clear();
        for (index, node) in nodes.enumerate() {
            self.add(index as u32, node);
        }
    }

    fn add(&mut self, index: u32, node: &Node) {
        match &node.kind {
            Kind::Text(text) => self.text.push_str(&text.text),
            Kind::Refusal(refusal) => self.text.push_str(&refusal.text),
            Kind::Reasoning(reasoning) => {
                let parts = match reasoning.text.is_empty() {
                    true => &reasoning.summary,
                    false => &reasoning.text,
                };
                for part in parts {
                    self.reasoning.push_str(&part.text);
                }
            }
            Kind::ToolCall(call) => {
                let arguments = call.arguments.clone().unwrap_or_default();
                self.calls.insert(index, (call.name.clone(), arguments));
            }
            _ => {}
        }
    }

    fn show(self) -> Value {
        let calls: Vec<Value> = self
            .calls
            .into_values()
            .map(|(name, arguments)| json!({"name": name, "arguments": arguments}))
            .collect();
        let finish = self.finish.map(|finish| match json!(finish) {
            Value::String(finish) => finish,
            finish => finish.to_string(),
        });
        json!({
            "text": self.text,
            "reasoning": (!self.reasoning.is_empty()).then_some(self.reasoning),
            "tool_calls": calls,
            "finish_reason": finish,
        })
    }
}
