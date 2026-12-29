//! Reads a stream.

use super::response::{fallback, read_end, read_error, read_head};
use super::usage::{self, Meter};
use super::{ORIGIN, blocks, citations};
use crate::urp::{
    ApiError, BuiltinCall, Citation, Delta, End, EventKind, Head, Kind, Message, MessageId, Native,
    Reader, ReasoningSurface, Role, Status, StreamEvent, ToolCall, Usage,
    codec::DecodeStream,
    codec::stream::Assembly,
    codec::value::{Object, is_filled, sealed, string, unsigned},
};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Debug, Default)]
pub struct StreamDecoder {
    assembly: Assembly,
    head: Head,
    /// The message object so far, for the head of the complete response.
    object: Object,
    /// Whether `object` has members that no `Start` or `Progress` told.
    updated: bool,
    message: Option<MessageId>,
    meter: Meter,
    /// The `message_delta` with the stop reason, and what later ones add to it. The usage can grow
    /// until the stream ends.
    last: Option<Object>,
    /// By their index on the wire.
    blocks: HashMap<u64, Block>,
}

#[derive(Debug, Clone, Copy)]
struct Block {
    node: u32,
    /// The block started with `{}` in the place of its arguments.
    placeholder: bool,
}

/// Reads one kind of frame. `None` for a frame that does not fit the stream so far.
type Read = fn(&mut StreamDecoder, &mut Reader) -> Option<()>;

impl StreamDecoder {
    pub fn new() -> Self {
        Self::default()
    }
}

impl DecodeStream for StreamDecoder {
    fn push(&mut self, name: Option<&str>, data: Value) -> Vec<StreamEvent> {
        if self.assembly.has_ended() {
            return Vec::new();
        }
        let kind = match data.get("type").and_then(Value::as_str) {
            Some(kind) => kind.to_owned(),
            None if data.get("error").is_some() => "error".to_owned(),
            None => name.unwrap_or_default().to_owned(),
        };
        let read: Read = match kind.as_str() {
            "error" => Self::error,
            "message_start" => Self::message_start,
            "content_block_start" => Self::block_start,
            "content_block_delta" => Self::block_delta,
            "content_block_stop" => Self::block_stop,
            "message_delta" => Self::message_delta,
            "message_stop" => Self::message_stop,
            _ => return self.opaque(kind, data),
        };
        let object = match data {
            Value::Object(object) => object,
            other => return self.opaque(kind, other),
        };
        match kind.as_str() {
            "message_delta" => {
                self.update(&object);
                if self.assembly.has_started() && (self.last.is_some() || has_stop_reason(&object))
                {
                    return self.hold(&object);
                }
            }
            "message_stop" => {
                if let Some(last) = self.last.take() {
                    return self.end(last);
                }
            }
            _ => {}
        }
        let mut reader = Reader::new(object);
        let in_order = kind == "error" || self.assembly.has_started() != (kind == "message_start");
        let _ = reader.take("type", string);
        let layout = match in_order.then(|| read(self, &mut reader)).flatten() {
            Some(()) => Some(reader.finish()),
            None => {
                self.assembly.error(ApiError {
                    code: Some("upstream_protocol_error".to_owned()),
                    message: Some(format!("the upstream sent an unexpected {kind}")),
                    ..ApiError::default()
                });
                None
            }
        };
        self.assembly.take(ORIGIN, Some(&kind), layout)
    }

    /// Some relays leave out `message_stop`.
    fn finish(&mut self) -> Vec<StreamEvent> {
        match self.last.take() {
            Some(last) if !self.assembly.has_ended() => self.end(last),
            _ => self.assembly.disconnected(),
        }
    }
}

impl StreamDecoder {
    fn opaque(&mut self, name: String, data: Value) -> Vec<StreamEvent> {
        self.assembly.push(EventKind::Opaque {
            origin: ORIGIN,
            name: name.clone(),
            data,
        });
        self.assembly.take(ORIGIN, Some(&name), None)
    }

    fn message_start(&mut self, reader: &mut Reader) -> Option<()> {
        self.object = reader.peek("message")?.as_object()?.clone();
        let totals = self.object.shift_remove("usage");
        let totals = totals.and_then(|usage| self.meter.add(&usage));
        self.head = reader.object("message", |message| {
            let _ = message.object("usage", usage::members);
            read_head(message)
        })?;
        self.head.native = Some(self.layout());
        self.assembly.head(self.head.clone());
        self.message = Some(self.assembly.open_message(Message::default()));
        self.usage(totals);
        Some(())
    }

    /// The layout of the message object so far.
    fn layout(&self) -> Native {
        let mut reader = Reader::new(self.object.clone());
        read_head(&mut reader);
        Native::new(ORIGIN, reader.finish())
    }

    /// Adds what a `message_delta` reports about the message, and not about its end.
    fn update(&mut self, frame: &Object) {
        let delta = frame.get("delta").and_then(Value::as_object);
        for (key, value) in frame.iter().chain(delta.into_iter().flatten()) {
            let is_typed = matches!(
                key.as_str(),
                "type" | "delta" | "usage" | "stop_reason" | "stop_sequence"
            );
            if !is_typed && !value.is_null() {
                let known = self.object.insert(key.clone(), value.clone());
                self.updated |= known.as_ref() != Some(value);
            }
        }
    }

    fn usage(&mut self, usage: Option<Usage>) {
        if let Some(usage) = usage {
            self.assembly.push(EventKind::Usage {
                usage: Box::new(usage),
            });
        }
    }

    /// Reads the usage object of a frame, and returns the totals.
    fn totals(&mut self, reader: &mut Reader) -> Option<Usage> {
        let totals = self.meter.add(reader.peek("usage")?);
        let _ = reader.object("usage", usage::members);
        totals
    }

    fn block_start(&mut self, reader: &mut Reader) -> Option<()> {
        let index = reader.take("index", unsigned)?;
        if self.blocks.contains_key(&index) {
            return None;
        }
        let mut node = reader.take("content_block", |block| {
            Ok(blocks::block(block, &Role::Assistant))
        })?;
        node.msg = self.message;
        let placeholder = arguments(&mut node.kind).is_some_and(|text| {
            let placeholder = text == "{}";
            if placeholder {
                text.clear();
            }
            placeholder
        });
        if let Some((from, to)) = fallback(&node) {
            self.head
                .requested_model
                .get_or_insert_with(|| from.to_owned());
            to.clone_into(&mut self.head.model);
            self.assembly.head(self.head.clone());
        }
        let node = self.assembly.open(node);
        self.blocks.insert(index, Block { node, placeholder });
        Some(())
    }

    /// The open block that a frame names.
    fn block(&self, reader: &mut Reader) -> Option<Block> {
        let index = reader.take("index", unsigned)?;
        let block = self.blocks.get(&index)?;
        self.assembly.is_open(block.node).then_some(*block)
    }

    fn block_delta(&mut self, reader: &mut Reader) -> Option<()> {
        let index = self.block(reader)?.node;
        let name = reader.peek("delta")?.get("type")?.as_str()?.to_owned();
        let read: fn(&mut Reader) -> Vec<Delta> =
            match (name.as_str(), &self.assembly.node(index).kind) {
                ("text_delta", Kind::Text(_)) => read_text,
                ("citations_delta", Kind::Text(_)) => read_citation,
                ("thinking_delta", Kind::Reasoning(_)) => read_thinking,
                ("signature_delta", Kind::Reasoning(_)) => read_signature,
                ("input_json_delta", Kind::ToolCall(_) | Kind::BuiltinCall(_)) => read_input,
                ("compaction_delta", Kind::Compaction(_)) => read_compaction,
                _ => {
                    let data = reader.take("delta", Ok)?;
                    let delta = Delta::Opaque {
                        origin: ORIGIN,
                        name,
                        data,
                    };
                    self.assembly.delta(index, delta);
                    return Some(());
                }
            };
        let deltas = reader.object("delta", |delta| {
            let deltas = read(delta);
            // Without a delta, only the layout knows what the frame was.
            if !deltas.is_empty() {
                let _ = delta.take("type", string);
            }
            deltas
        })?;
        if deltas.is_empty() {
            self.assembly.push(EventKind::Echo { index: Some(index) });
        }
        for delta in deltas {
            self.assembly.delta(index, delta);
        }
        Some(())
    }

    fn block_stop(&mut self, reader: &mut Reader) -> Option<()> {
        let Block { node, placeholder } = self.block(reader)?;
        let complete = placeholder
            .then(|| self.assembly.node(node))
            .filter(|node| is_unfilled(&node.kind))
            .cloned()
            .map(|mut node| {
                // Nothing came to replace the placeholder, so it was the value.
                if let Some(text) = arguments(&mut node.kind) {
                    text.push_str("{}");
                }
                node
            });
        let complete = complete.or_else(|| super::search::complete(self.assembly.node(node)));
        self.assembly.close(node, complete);
        Some(())
    }

    fn message_delta(&mut self, reader: &mut Reader) -> Option<()> {
        let usage = self.totals(reader);
        self.usage(usage);
        Some(())
    }

    /// Tells the usage of a frame now, and the rest of it at the end.
    fn hold(&mut self, frame: &Object) -> Vec<StreamEvent> {
        let usage = frame.get("usage").and_then(|usage| self.meter.add(usage));
        self.usage(usage);
        usage::merge(self.last.get_or_insert_default(), frame);
        self.assembly.take(ORIGIN, Some("message_delta"), None)
    }

    fn end(&mut self, last: Object) -> Vec<StreamEvent> {
        let mut reader = Reader::new(last);
        let _ = reader.take("type", string);
        if self.updated {
            self.head.native = Some(self.layout());
            self.assembly.head(self.head.clone());
        }
        let usage = self.totals(&mut reader);
        let end = reader.object("delta", read_end);
        let mut end = end.unwrap_or_else(|| End::new(Status::Completed));
        end.usage = usage.or_else(|| self.meter.total());
        self.done(end);
        self.assembly
            .take(ORIGIN, Some("message_delta"), Some(reader.finish()))
    }

    /// The end of an upstream that gave no stop reason.
    fn message_stop(&mut self, _reader: &mut Reader) -> Option<()> {
        let mut end = End::new(Status::Completed);
        end.usage = self.meter.total();
        self.done(end);
        Some(())
    }

    fn done(&mut self, end: End) {
        let output = self.assembly.streamed(0..self.blocks.len() as u32);
        self.assembly.done(output, end);
    }

    fn error(&mut self, reader: &mut Reader) -> Option<()> {
        // Before the start of a message, an error is the only event that can come.
        if self.assembly.has_started() {
            let usage = self.totals(reader);
            self.usage(usage);
        }
        let error = reader.take("error", read_error).unwrap_or_default();
        self.assembly.error(error);
        Some(())
    }
}

fn has_stop_reason(frame: &Object) -> bool {
    let delta = frame.get("delta");
    is_filled(delta.and_then(|delta| delta.get("stop_reason")))
}

/// The arguments of a call that a stream sends in pieces.
fn arguments(kind: &mut Kind) -> Option<&mut String> {
    match kind {
        Kind::ToolCall(ToolCall { arguments, .. })
        | Kind::BuiltinCall(BuiltinCall { arguments, .. }) => arguments.as_mut(),
        _ => None,
    }
}

fn is_unfilled(kind: &Kind) -> bool {
    match kind {
        Kind::ToolCall(ToolCall { arguments, .. })
        | Kind::BuiltinCall(BuiltinCall { arguments, .. }) => arguments.as_deref() == Some(""),
        _ => false,
    }
}

fn text_delta(text: String, citations: Vec<Citation>) -> Delta {
    Delta::Text {
        text,
        logprobs: Vec::new(),
        citations,
    }
}

fn read_text(delta: &mut Reader) -> Vec<Delta> {
    let text = delta.take("text", string);
    text.map(|text| text_delta(text, Vec::new()))
        .into_iter()
        .collect()
}

fn read_citation(delta: &mut Reader) -> Vec<Delta> {
    let citation = delta.take("citation", citations::read);
    citation
        .map(|citation| text_delta(String::new(), vec![citation]))
        .into_iter()
        .collect()
}

fn read_thinking(delta: &mut Reader) -> Vec<Delta> {
    let thinking = delta.take("thinking", string);
    thinking
        .map(|text| Delta::Reasoning {
            surface: ReasoningSurface::Summary,
            part: 0,
            text,
            logprobs: Vec::new(),
        })
        .into_iter()
        .collect()
}

fn read_signature(delta: &mut Reader) -> Vec<Delta> {
    let signature = delta.take("signature", sealed(ORIGIN));
    signature
        .map(|sealed| Delta::Sealed {
            // An envelope of another gateway arrives whole.
            complete: sealed.model.is_some(),
            sealed,
        })
        .into_iter()
        .collect()
}

fn read_input(delta: &mut Reader) -> Vec<Delta> {
    let json = delta.take("partial_json", string);
    json.map(|text| Delta::Arguments { text })
        .into_iter()
        .collect()
}

fn read_compaction(delta: &mut Reader) -> Vec<Delta> {
    let summary = delta.take("content", string);
    let state = delta.take("encrypted_content", sealed(ORIGIN));
    let summary = summary.map(|text| Delta::Summary { text });
    let state = state.map(|sealed| Delta::Sealed {
        sealed,
        complete: true,
    });
    summary.into_iter().chain(state).collect()
}
