//! Writes a stream.
//!
//! Only one block can be open at a time, while a stream of another protocol may have several open
//! nodes. The node that got the wire first keeps it, and the others wait in their order. Text and
//! thoughts do not make others wait: their block ends when another kind of node has something to
//! say, and they go on in a new block later.

use super::reply::{Seen, carrier, failure, shown_model, write_end, write_head};
use super::track::Track;
use super::write::{Side, block};
use super::{ORIGIN, citations, error, usage};
use crate::urp::{
    ApiError, Delta, End, EventKind, Fallback, Head, Kind, Layout, Losses, Native, Node, Protocol,
    Shape, StreamEvent, StreamedNode, Usage,
    codec::value::{Object, Put},
    codec::{Client, EncodeStream, WireFrame},
    tool_call_json::tool_call_arguments_for_wire,
};
use serde_json::{Map, Value, json};
use std::collections::VecDeque;

const DELTA: &str = "content_block_delta";

/// Members of a message that `message_delta` reports.
const LATE: [&str; 5] = [
    "stop_details",
    "container",
    "context_management",
    "safeguard_results",
    "title",
];

#[derive(Debug)]
pub struct StreamEncoder {
    /// The model that the client named, and the ones that it accepts instead.
    asked: String,
    fallback: Option<Fallback>,
    request_id: Option<String>,
    /// The model that answers.
    answered: String,
    envelopes: bool,
    usage: Option<Usage>,
    /// Members of a complete response that a stream reports at the end.
    late: Object,
    seen: Seen,
    open: Option<Open>,
    waiting: VecDeque<Track>,
    next_index: u32,
    ended: bool,
    /// The upstream splits words, see [`is_fragment`](super::track::is_fragment). Their block stays
    /// open until something else comes.
    fragments: bool,
    /// The name and the layout of the native frame behind this batch, for the frame of that name.
    native: Option<(String, Layout)>,
    frames: Vec<WireFrame>,
    losses: Losses,
}

#[derive(Debug)]
struct Open {
    track: Track,
    signature: crate::urp::codec::seal::Fragments,
    /// Index of the block on the wire.
    index: u32,
}

impl StreamEncoder {
    pub fn new(client: &Client<'_>) -> Self {
        Self {
            asked: client.model.to_owned(),
            fallback: client.request.fallback.clone(),
            request_id: client.request_id.map(str::to_owned),
            answered: String::new(),
            envelopes: client.envelopes,
            usage: None,
            late: Object::new(),
            seen: Seen::default(),
            open: None,
            waiting: VecDeque::new(),
            next_index: 0,
            ended: false,
            fragments: false,
            native: None,
            frames: Vec::new(),
            losses: Losses::default(),
        }
    }
}

impl EncodeStream for StreamEncoder {
    fn push(&mut self, mut events: Vec<StreamEvent>) -> Vec<WireFrame> {
        self.native = events.first_mut().and_then(|event| {
            let frame = event.frame.as_mut()?;
            let native = frame.native.take()?;
            self.fragments |= native.origin() == Protocol::Gemini;
            let layout = native.into_layout(ORIGIN)?;
            Some((frame.name.take()?, layout))
        });
        let mut broken = false;
        for event in &mut events {
            match &mut event.kind {
                // The first frame of a message already reports it.
                EventKind::Usage { usage } => self.usage = Some(std::mem::take(usage)),
                EventKind::Done { end, .. } => broken |= failure(end).is_some(),
                EventKind::Error { .. } => broken = true,
                _ => {}
            }
        }
        for event in events {
            // A client runs a call whose block has ended, so a failure leaves the block open.
            let ends_node = matches!(event.kind, EventKind::NodeDone { .. });
            if !self.ended && !(broken && ends_node) {
                self.event(event.kind);
            }
        }
        if let Some(layout) = self.take_native("message_delta") {
            self.progress(layout);
        }
        std::mem::take(&mut self.frames)
    }
}

impl StreamEncoder {
    fn event(&mut self, event: EventKind) {
        match event {
            EventKind::Start { head } => self.start(*head),
            EventKind::Progress { head } => self.answered = head.model,
            EventKind::NodeStart { index, node } => {
                self.enqueue(Some(index), *node, false);
                self.advance();
            }
            EventKind::NodeDelta { index, delta } => self.node_delta(index, delta),
            EventKind::NodeDone { index, node } => self.node_done(index, *node),
            EventKind::Done { output, end, .. } => self.done(output, *end),
            EventKind::Error { error } => self.error(*error),
            EventKind::Echo { index } => self.echo(index),
            EventKind::Opaque { origin, name, data } if origin == ORIGIN => {
                self.frames.push(WireFrame {
                    name: Some(name.into()),
                    data,
                });
            }
            // The protocol has no frame for these, and `push` took the usage.
            EventKind::Opaque { .. }
            | EventKind::Usage { .. }
            | EventKind::MessageStart { .. }
            | EventKind::MessageDone { .. } => {}
            EventKind::NodeAmend {
                index, citations, ..
            } => {
                if let Some(open) = &self.open
                    && open.track.shape == Shape::Text
                    && open.track.index == Some(index)
                {
                    for citation in citations.into_iter().filter_map(citations::write) {
                        self.delta_frame("citations_delta", "citation", citation);
                    }
                }
            }
        }
    }

    fn take_native(&mut self, name: &str) -> Option<Layout> {
        let native = self.native.take_if(|(native, _)| native == name)?;
        Some(native.1)
    }

    fn frame(&mut self, name: &'static str, object: Object) {
        let layout = self.take_native(name).unwrap_or_default();
        self.fill_frame(name, layout, object);
    }

    /// A native frame gets the values that it had, and no other ones.
    fn fill_frame(&mut self, name: &'static str, layout: Layout, object: Object) {
        let mut typed = Map::new();
        if layout.is_empty() || layout.is_typed("type") {
            typed.put("type", name);
        }
        typed.extend(object);
        if !layout.is_empty() {
            typed = layout.fill_reported(typed);
        }
        self.frames.push(WireFrame {
            name: Some(name.into()),
            data: Value::Object(typed),
        });
    }

    fn start(&mut self, head: Head) {
        self.answered.clone_from(&head.model);
        let shown = shown_model(&head, &self.asked, self.fallback.as_ref()).to_owned();
        let frame = self.take_native("message_start").unwrap_or_default();
        let complete = head.native.clone();
        let (mut message, _, extra) = write_head(head, shown);
        if let Some(native) = frame.nested("message") {
            self.put_usage(native, &mut message);
        } else {
            message.put("content", json!([]));
            message.put("stop_reason", Value::Null);
            message.put("stop_sequence", Value::Null);
            let usage = self.usage.clone().unwrap_or_default();
            message.put("usage", usage::write(usage, &mut self.losses));
            let complete = complete.filter(|native| native.origin() == ORIGIN);
            for (key, value) in complete.iter().flat_map(Native::unknown) {
                let part = match LATE.contains(&key.as_str()) {
                    true => &mut self.late,
                    false => &mut message,
                };
                part.put(&key, value.clone());
            }
        }
        let mut object = Map::new();
        object.put("message", message);
        self.fill_frame("message_start", frame, object);
        if let Some(frame) = self.frames.last_mut()
            && let Some(Value::Object(message)) = frame.data.get_mut("message")
        {
            message.extend(extra);
        }
    }

    /// Repeats the totals in a native object that has some of them.
    fn put_usage(&mut self, native: &Layout, object: &mut Object) {
        if let Some(counts) = native.nested("usage")
            && let Some(usage) = self.usage.clone()
        {
            object.put(
                "usage",
                usage::write_members(usage, counts, &mut self.losses),
            );
        }
    }

    /// Puts a node into the line for the wire.
    fn enqueue(&mut self, index: Option<u32>, mut node: Node, done: bool) {
        if done || !matches!(node.kind, Kind::BuiltinCall(_)) {
            self.seen.add(&node.kind);
        }
        let carrier = carrier(&mut node).map(Track::carrier);
        let leads = matches!(node.kind, Kind::ToolCall(_));
        let continues = matches!(&node.kind, Kind::Reasoning(thought) if thought.continues);
        let same = self.open.as_ref().map(|open| &open.track);
        let same = same.filter(|track| continues && track.shape == Shape::Reasoning);
        let same = same.map(|track| track.progress.same_thought());
        let joins = same.is_some();
        let mut track = Track::new(index, node, done, same.unwrap_or_default());
        // A complete response has no frames, but its nodes tell.
        self.fragments |= track.fragment;
        if joins {
            return self.go_on(track);
        }
        track.signed = leads && carrier.is_some();
        let (before, after) = if leads {
            (carrier, None)
        } else {
            (None, carrier)
        };
        self.waiting.extend(before);
        self.waiting.push_back(track);
        // Any other node brings its signature again when it is complete.
        self.waiting.extend(after.filter(|_| done));
    }

    fn node_delta(&mut self, index: u32, mut delta: Delta) {
        if let Some(open) = &mut self.open
            && open.track.index == Some(index)
        {
            if open.track.progress.add(&mut delta) {
                self.write_delta(delta);
            }
            return;
        }
        let mut waiting = self.waiting.iter_mut();
        if let Some(track) = waiting.find(|track| track.index == Some(index))
            && track.progress.add(&mut delta)
        {
            track.pending.push(delta);
            self.advance();
        }
    }

    fn node_done(&mut self, index: u32, mut node: Node) {
        if matches!(node.kind, Kind::BuiltinCall(_)) {
            self.seen.add(&node.kind);
        }
        let leads = matches!(node.kind, Kind::ToolCall(_));
        let carrier = carrier(&mut node).map(Track::carrier);
        if let Some(open) = &self.open
            && open.track.index == Some(index)
        {
            let stays = self.fragments && open.track.takes_fragment();
            for delta in open.track.progress.rest(node) {
                self.write_delta(delta);
            }
            if stays && let Some(open) = &mut self.open {
                open.track.done = true;
            } else {
                self.close();
            }
            // A signature stands before its call, so one that comes this late has no place.
            self.waiting.extend(carrier.filter(|_| !leads));
        } else if let Some(at) = self.waiting.iter().position(|t| t.index == Some(index)) {
            let track = &mut self.waiting[at];
            let signed = track.signed;
            track.finish(node);
            if let Some(carrier) = carrier.filter(|_| !signed) {
                self.waiting
                    .insert(if leads { at } else { at + 1 }, carrier);
            }
        }
        self.advance();
    }

    /// Gives the wire to the waiting nodes, as far as the open block allows.
    fn advance(&mut self) {
        self.drain(false);
    }

    fn drain(&mut self, finish: bool) {
        while !self.ended {
            self.waiting.retain(|track| !track.done || track.is_ready());
            let Some(at) = self.waiting.iter().position(Track::is_ready) else {
                return;
            };
            if !finish && self.waiting[at].shape == Shape::BuiltinCall && !self.waiting[at].native {
                let (calls, rest) = self.waiting.make_contiguous().split_at_mut(at + 1);
                if super::search::awaiting_titles(&mut calls[at], rest.first()) {
                    return;
                }
            }
            let next = &self.waiting[at];
            if let Some(open) = &self.open
                && !open.track.yields_to(next)
            {
                return;
            }
            let goes_on = self.open.as_ref().is_some_and(|open| {
                open.track.done && next.fragment && open.track.shape == next.shape
            });
            let Some(next) = self.waiting.remove(at) else {
                return;
            };
            if goes_on {
                self.go_on(next);
            } else {
                self.open(next);
            }
        }
    }

    /// Hands the open block over to another node.
    fn go_on(&mut self, mut next: Track) {
        let pending = std::mem::take(&mut next.pending);
        if let Some(open) = &mut self.open {
            open.track = next;
        }
        for delta in pending {
            self.write_delta(delta);
        }
    }

    fn open(&mut self, mut track: Track) {
        let mut value = match (track.head.take(), track.shape) {
            (Some(node), _) if super::search::translated(&node) => {
                if let Some([call, result]) = super::search::blocks(node) {
                    self.search_blocks(call, result);
                }
                return;
            }
            (Some(node), _) => {
                let side = Side::Client {
                    issuer: self.envelopes.then_some(&self.answered),
                };
                match block(node, side, &mut self.losses) {
                    Ok(Some(value)) => value,
                    Ok(None) => return,
                    Err(error) => {
                        return self.error(ApiError {
                            message: Some(error.to_string()),
                            ..ApiError::default()
                        });
                    }
                }
            }
            (None, Shape::Reasoning) => {
                json!({"type": "thinking", "thinking": "", "signature": ""})
            }
            (None, _) => json!({"type": "text", "text": ""}),
        };
        // Some clients read the words of a block only from its deltas.
        let words = value.get_mut("text").filter(|_| !track.native);
        let words = words.map(Value::take);
        if let Some(Value::String(text)) = words {
            value["text"] = "".into();
            self.start_block(value, track, Some(text));
        } else {
            self.start_block(value, track, None);
        }
    }

    fn search_blocks(&mut self, mut call: Value, result: Value) {
        if let Some(open) = self.close()
            && !open.done
        {
            self.waiting.push_front(open.paused());
        }
        let input = std::mem::replace(&mut call["input"], json!({}));
        for (value, input) in [(call, Some(input)), (result, None)] {
            let index = self.next_index;
            self.next_index += 1;
            self.frame(
                "content_block_start",
                Object::from_iter([
                    ("index".into(), index.into()),
                    ("content_block".into(), value),
                ]),
            );
            if let Some(input) = input {
                let delta = json!({"type":"input_json_delta", "partial_json":input.to_string()});
                self.frame(
                    DELTA,
                    Object::from_iter([("index".into(), index.into()), ("delta".into(), delta)]),
                );
            }
            self.frame(
                "content_block_stop",
                Object::from_iter([("index".into(), index.into())]),
            );
        }
    }

    fn start_block(&mut self, value: Value, mut track: Track, words: Option<String>) {
        if let Some(open) = self.close() {
            self.waiting.push_front(open.paused());
        }
        let index = self.next_index;
        self.next_index += 1;
        let mut object = Map::new();
        object.put("index", index);
        object.put("content_block", value);
        self.frame("content_block_start", object);
        let ends = track.done && !(self.fragments && track.takes_fragment());
        let pending = std::mem::take(&mut track.pending);
        self.open = Some(Open {
            track,
            index,
            signature: Default::default(),
        });
        if let Some(text) = words {
            self.write_delta(Delta::Text {
                text,
                logprobs: Vec::new(),
                citations: Vec::new(),
            });
        }
        for delta in pending {
            self.write_delta(delta);
        }
        if ends {
            self.close();
        }
    }

    fn close(&mut self) -> Option<Track> {
        let model = self.envelopes.then_some(self.answered.as_str());
        if let Some(tail) = self.open.as_mut()?.signature.finish(ORIGIN, model) {
            self.delta_frame("signature_delta", "signature", tail);
        }
        let Open { track, index, .. } = self.open.take()?;
        let mut object = Map::new();
        object.put("index", index);
        self.frame("content_block_stop", object);
        Some(track)
    }

    /// Writes a delta of the open block. One without content is only a frame of its own when the
    /// upstream sent it so.
    fn write_delta(&mut self, delta: Delta) {
        let native = matches!(&self.native, Some((name, _)) if name == DELTA);
        match delta {
            Delta::Text {
                text,
                logprobs: _,
                citations,
            } => {
                if !text.is_empty() || (native && citations.is_empty()) {
                    self.delta_frame("text_delta", "text", text);
                }
                for citation in citations.into_iter().filter_map(citations::write) {
                    self.delta_frame("citations_delta", "citation", citation);
                }
            }
            Delta::Reasoning { text, .. } => {
                if native || !text.is_empty() {
                    self.delta_frame("thinking_delta", "thinking", text);
                }
            }
            Delta::Sealed { sealed, complete } => {
                let model = self.envelopes.then_some(self.answered.as_str());
                let Some(open) = &mut self.open else { return };
                let Some(state) = open.signature.piece(sealed, complete, ORIGIN, model) else {
                    return;
                };
                if open.track.shape == Shape::Compaction {
                    self.compaction_frame("encrypted_content", state);
                } else {
                    self.delta_frame("signature_delta", "signature", state);
                }
            }
            Delta::Summary { text } => self.compaction_frame("content", text),
            Delta::Arguments { text } => {
                if native {
                    self.delta_frame("input_json_delta", "partial_json", text);
                } else if !text.is_empty() {
                    let text = tool_call_arguments_for_wire(text);
                    self.delta_frame("input_json_delta", "partial_json", text);
                }
            }
            Delta::Opaque { origin, data, .. } => {
                if origin == ORIGIN
                    && let Some(open) = &self.open
                {
                    let mut object = Map::new();
                    object.put("index", open.index);
                    object.put("delta", data);
                    self.frame(DELTA, object);
                }
            }
            // The complete node repeats what these say, as far as a client can show it.
            Delta::ReasoningPartDone { .. }
            | Delta::Signature { .. }
            | Delta::Preview { .. }
            | Delta::Recording { .. }
            | Delta::Transcript { .. }
            | Delta::Generated { .. } => {}
        }
    }

    fn delta_frame(&mut self, kind: &str, key: &str, value: impl Into<Value>) {
        let Some(open) = &self.open else { return };
        let mut delta = Map::new();
        delta.put("type", kind);
        delta.put(key, value);
        let mut object = Map::new();
        object.put("index", open.index);
        object.put("delta", delta);
        self.frame(DELTA, object);
    }

    /// One frame carries both forms of a summary.
    fn compaction_frame(&mut self, key: &str, value: String) {
        let last = self.frames.last_mut().map(|frame| &mut frame.data["delta"]);
        match last {
            Some(delta) if delta["type"] == "compaction_delta" => delta[key] = value.into(),
            _ => self.delta_frame("compaction_delta", key, value),
        }
    }

    /// Repeats a native delta that holds nothing for a typed field.
    fn echo(&mut self, index: Option<u32>) {
        if let Some(open) = &self.open
            && open.track.index == index
            && let Some(layout) = self.native.take_if(|(name, _)| name == DELTA)
        {
            let mut object = Map::new();
            object.put("index", open.index);
            object.put("delta", Map::new());
            self.fill_frame(DELTA, layout.1, object);
        }
    }

    /// Repeats a native frame with new totals.
    fn progress(&mut self, layout: Layout) {
        let mut object = Map::new();
        object.put("delta", Map::new());
        self.put_usage(&layout, &mut object);
        self.fill_frame("message_delta", layout, object);
    }

    fn done(&mut self, output: Vec<StreamedNode>, end: End) {
        if let Some(error) = failure(&end) {
            return self.error(error);
        }
        self.close();
        for track in &mut self.waiting {
            track.done = true;
        }
        for entry in output {
            if entry.index.is_none() {
                self.enqueue(None, entry.node, true);
            }
        }
        self.drain(true);
        if self.ended {
            return;
        }
        let layout = self.take_native("message_delta").unwrap_or_default();
        if self.next_index == 0
            && layout.is_empty()
            && let Some(error) = super::reply::missing_answer(&end)
        {
            return self.error(error);
        }
        let own = layout.nested("delta").cloned().unwrap_or_default();
        let mut delta = Map::new();
        let usage = write_end(end, self.seen, &own, &mut delta, &mut self.losses);
        self.usage = usage.or(self.usage.take());
        if layout.is_empty() {
            super::search::count(self.seen.searches, &mut self.usage);
        }
        let mut object = Map::new();
        if layout.is_empty() {
            let context = self.late.shift_remove("context_management");
            delta.extend(std::mem::take(&mut self.late));
            let usage = self.usage.take().unwrap_or_default();
            object.put("delta", delta);
            object.put("usage", usage::write(usage, &mut self.losses));
            object.put_some("context_management", context);
        } else {
            object.put("delta", delta);
            self.put_usage(&layout, &mut object);
        }
        self.fill_frame("message_delta", layout, object);
        self.frame("message_stop", Map::new());
        self.ended = true;
    }

    fn error(&mut self, error: ApiError) {
        let layout = self.take_native("error").unwrap_or_default();
        let mut object = Map::new();
        object.put("error", error::write(error));
        self.put_usage(&layout, &mut object);
        self.fill_frame("error", layout, object);
        if let Some(id) = self.request_id.take()
            && let Some(frame) = self.frames.last_mut()
        {
            frame.data["request_id"] = id.into();
        }
        self.ended = true;
    }
}
