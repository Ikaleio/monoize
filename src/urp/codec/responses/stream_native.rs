//! Writes the frames of this protocol back as they came.
//!
//! The provider tells the client everything itself, so a frame in stays a frame out. This module
//! fills it with what its events say, and only writes other frames when a transform turned a node
//! into something that the frame cannot hold.

use super::events::{self, Place, words_of};
use super::repeats::words;
use super::response;
use super::stream_encode::{Body, Item, StreamEncoder, Track};
use super::{ORIGIN, citations, error, parts};
use crate::urp::{
    ApiError, Delta, EventKind, Frame, Kind, Layout, Message, MessageId, Node, Role, Slot, Source,
    Unsupported,
    codec::WireFrame,
    codec::media::write_base64,
    codec::openai::write_logprobs,
    codec::stream::apply_delta,
    codec::value::{Object, Put},
};
use serde_json::{Map, Value};
use std::borrow::Cow;

impl StreamEncoder {
    pub(super) fn push_group(&mut self, frame: Option<Frame>, events: Vec<EventKind>) {
        let given = frame.as_ref().and_then(|frame| frame.name.clone());
        if let Some(frame) = &frame {
            // A transform took away a frame, or what was in it.
            let opaque = |event: &EventKind| matches!(event, EventKind::Opaque { .. });
            self.changed |= frame.seq != self.next_frame;
            self.changed |= frame.native.is_none() && !events.iter().all(opaque);
            self.next_frame = frame.seq + 1;
        }
        let own = frame.and_then(|frame| {
            let layout = frame.native?.into_layout(ORIGIN)?;
            self.named = frame.name.is_some();
            let event = match layout.get("type") {
                Some(Slot::Raw(Value::String(name))) => name.clone(),
                // An error frame needs no type to be recognized.
                _ => frame.name.clone().unwrap_or_else(|| "error".to_owned()),
            };
            Some((event, frame.name, layout))
        });
        let written = match own {
            Some((event, name, layout)) if self.fits(&event, &events) => {
                let event = event.strip_prefix(events::PREFIX).unwrap_or(&event);
                self.pass(event, name, layout, events)
            }
            _ => events.into_iter().try_for_each(|event| match event {
                _ if self.ended => Ok(()),
                EventKind::Opaque {
                    origin: ORIGIN,
                    data,
                    ..
                } => {
                    self.pass_opaque(given.clone(), data);
                    Ok(())
                }
                event => self.write(event),
            }),
        };
        if let Err(error) = written {
            self.report(ApiError {
                code: Some("unsupported_content".to_owned()),
                message: Some(error.to_string()),
                ..ApiError::default()
            });
        }
    }

    /// Whether the events of a frame still say what the frame is for.
    fn fits(&self, name: &str, events: &[EventKind]) -> bool {
        let event = name.strip_prefix(events::PREFIX).unwrap_or(name);
        match event {
            "created" | "queued" | "in_progress" => events
                .iter()
                .any(|event| matches!(event, EventKind::Start { .. } | EventKind::Progress { .. })),
            "completed" | "incomplete" | "failed" | "cancelled" => events
                .iter()
                .any(|event| matches!(event, EventKind::Done { .. })),
            "error" => events
                .iter()
                .any(|event| matches!(event, EventKind::Error { .. })),
            events::ITEM_ADDED => events.iter().any(|event| match event {
                EventKind::MessageStart { .. } => true,
                EventKind::NodeStart { node, .. } => !parts::is_part(node),
                _ => false,
            }),
            events::ITEM_DONE => events.iter().any(|event| match event {
                EventKind::MessageStart { .. } => true,
                EventKind::MessageDone { id, .. } => {
                    let item = self.messages.get(id).map(|item| &self.items[*item]);
                    item.is_some_and(|item| item.native && !item.done)
                }
                EventKind::NodeStart { node, .. } => !parts::is_part(node),
                EventKind::NodeDone { index, node } => {
                    !parts::is_part(node) && self.is_native(*index)
                }
                _ => false,
            }),
            _ => match events {
                [EventKind::Echo { index: None }] => true,
                _ => self.fits_node(event, events),
            },
        }
    }

    fn is_native(&self, index: u32) -> bool {
        self.nodes.get(&index).is_some_and(|track| track.native)
    }

    fn fits_node(&self, name: &str, events: &[EventKind]) -> bool {
        let Some(index) = events.iter().rev().find_map(index_of) else {
            return false;
        };
        let started = events.iter().find_map(|event| match event {
            EventKind::NodeStart { index: at, node } if *at == index => Some(node.as_ref()),
            _ => None,
        });
        let known = self.nodes.get(&index).filter(|track| track.native);
        let Some(node) = known.map(|track| &track.node).or(started) else {
            return false;
        };
        let item = node.msg.and_then(|id| self.messages.get(&id));
        if started.is_some() && item.is_some_and(|item| self.items[*item].done) {
            return false;
        }
        let kind = &node.kind;
        let thinks = matches!(kind, Kind::Reasoning(_));
        let told = events.iter().find_map(|event| match event {
            EventKind::NodeDelta {
                delta: Delta::Reasoning { surface, .. } | Delta::ReasoningPartDone { surface, .. },
                ..
            } => Some(*surface),
            _ => None,
        });
        if let Some((words, _)) = words_of(name) {
            return match words.place {
                Place::Text => matches!(kind, Kind::Text(_)),
                Place::Refusal => matches!(kind, Kind::Refusal(_)),
                Place::Thought(surface) => thinks && told.is_none_or(|told| told == surface),
                Place::Arguments => matches!(kind, Kind::ToolCall(_) | Kind::BuiltinCall(_)),
            };
        }
        match name {
            events::PART_ADDED | events::PART_DONE => thinks || parts::is_part(node),
            events::SUMMARY_ADDED | events::SUMMARY_DONE => thinks,
            events::ANNOTATION => matches!(kind, Kind::Text(_)),
            events::RECORDING | events::TRANSCRIPT => matches!(kind, Kind::Media(_)),
            _ => !parts::is_part(node),
        }
    }

    fn pass(
        &mut self,
        event: &str,
        name: Option<String>,
        layout: Layout,
        events: Vec<EventKind>,
    ) -> Result<(), Unsupported> {
        let mut members = Map::new();
        let mut extra = Map::new();
        let about = events.iter().rev().find_map(index_of);
        for kind in events {
            match kind {
                EventKind::Start { head } | EventKind::Progress { head } => {
                    self.learn(*head);
                    let response = layout.nested("response");
                    if response.is_some() {
                        let head = self.head.clone();
                        let (response, more) =
                            response::write_head(head, &self.recipient, response);
                        members.put("response", response);
                        extra = more;
                    }
                }
                EventKind::MessageStart { id, message } => {
                    let written = self.adopt_message(id, *message, event, &layout)?;
                    members.extend(written);
                }
                EventKind::MessageDone { id, message } => {
                    let written = self.end_message(id, *message, event)?;
                    members.extend(written);
                }
                EventKind::NodeStart { index, node } => {
                    self.adopt_node(index, *node, &layout)?;
                    let written = self.told(index, event)?;
                    members.extend(written);
                }
                EventKind::NodeDelta { index, delta } => {
                    if let Some(track) = self.nodes.get_mut(&index) {
                        apply_delta(&mut track.node, &delta);
                    }
                    if self.changed
                        && words_of(event).is_some()
                        && let Delta::Reasoning { surface, part, .. } = &delta
                    {
                        // A transform can have taken away the event that starts the part.
                        self.open_thought(index, *surface, *part);
                    }
                    let written = self.told(index, event)?;
                    members.extend(written);
                    members.extend(self.delta_members(&layout, delta));
                }
                EventKind::NodeDone { index, node } => {
                    let written = self.end_node(index, *node, event)?;
                    members.extend(written);
                }
                EventKind::NodeAmend {
                    index,
                    citations,
                    logprobs,
                } => {
                    self.amend(index, &citations, logprobs);
                    let mut written = citations::write_all(citations, &mut self.losses);
                    members.put_some("annotation", written.pop());
                    members.extend(self.address(index));
                }
                EventKind::Echo { index: Some(index) } => {
                    members.extend(self.address(index));
                    members.extend(self.repeated(index, event, &layout));
                }
                EventKind::Done {
                    messages,
                    output,
                    end,
                } => {
                    self.settle("completed")?;
                    // A late node belongs to a message that the client knows.
                    let output = output
                        .into_iter()
                        .map(|entry| (entry.index.unwrap_or(u32::MAX), entry.node));
                    let response = self.final_response(messages, output.collect(), *end)?;
                    members.put("response", response);
                }
                // Only the frame of a socket names a status, and holds the error as an object.
                EventKind::Error { error } if !self.on_socket && layout.is_typed("status") => {
                    self.report(*error);
                    return Ok(());
                }
                EventKind::Error { error } => {
                    self.ended = true;
                    members = error::write_frame(*error, Some(&layout));
                }
                EventKind::Echo { index: None }
                | EventKind::Usage { .. }
                | EventKind::Opaque { .. } => {}
            }
        }
        if let Some(index) = about {
            self.note(index, event, &layout);
        }
        self.pass_frame(name, layout, members, extra);
        Ok(())
    }

    fn pass_frame(
        &mut self,
        name: Option<String>,
        layout: Layout,
        mut members: Object,
        extra: Object,
    ) {
        if let Some(Slot::Raw(number)) = layout.get("sequence_number") {
            members.put_some("sequence_number", self.renumber(number));
        }
        let mut data = layout.fill_reported(members);
        if let Some(Value::Object(response)) = data.get_mut("response") {
            response.extend(extra);
        }
        self.frames.push(WireFrame {
            name: name.map(Cow::Owned),
            data: Value::Object(data),
        });
    }

    /// The number of a frame of the provider, after the frames that were added before it.
    fn renumber(&mut self, number: &Value) -> Option<u64> {
        let number = number.as_u64()? + self.added;
        self.next = number + 1;
        Some(number)
    }

    /// Writes an event that URP does not know.
    pub(super) fn pass_opaque(&mut self, name: Option<String>, mut data: Value) {
        let id = data.get("item_id").and_then(Value::as_str);
        let known = self
            .items
            .iter()
            .find(|item| id.is_some() && item.id.as_deref() == id);
        if let (Some(item), Some(at)) = (known, data.get_mut("output_index")) {
            *at = item.at.into();
        }
        if let Some(number) = data.get_mut("sequence_number")
            && let Some(new) = self.renumber(number)
        {
            *number = new.into();
        }
        self.frames.push(WireFrame {
            name: name.map(Cow::Owned),
            data,
        });
    }

    fn adopt(&mut self, id: Option<String>, body: Body, layout: &Layout) -> usize {
        let at = self.position(raw_position(layout, "output_index"));
        self.items.push(Item {
            at,
            id,
            done: false,
            native: true,
            body,
        });
        self.items.len() - 1
    }

    fn adopt_message(
        &mut self,
        id: MessageId,
        message: Message,
        event: &str,
        layout: &Layout,
    ) -> Result<Object, Unsupported> {
        self.settle("completed")?;
        let mut members = Map::new();
        let added = (event == events::ITEM_ADDED).then(|| message.clone());
        let native = message.id.clone();
        let body = Body::Message {
            border: None,
            message,
            nodes: Vec::new(),
        };
        let item = self.adopt(native, body, layout);
        self.messages.insert(id, item);
        members.put("output_index", self.items[item].at);
        if let Some(message) = added {
            members.put_some("item", self.native_message(message, Vec::new())?);
        }
        Ok(members)
    }

    fn adopt_node(&mut self, index: u32, node: Node, layout: &Layout) -> Result<(), Unsupported> {
        self.count(index);
        let own = node.msg.and_then(|id| self.messages.get(&id)).copied();
        let mut part = 0;
        let item = match own {
            Some(item) => {
                if let Body::Message { nodes, .. } = &mut self.items[item].body {
                    let next = nodes.len() as u64;
                    nodes.push(index);
                    let wanted = raw_position(layout, "content_index");
                    part = wanted.filter(|_| !self.changed).unwrap_or(next);
                }
                item
            }
            None => {
                self.settle("completed")?;
                self.adopt(node.id.clone(), Body::Nodes(vec![index]), layout)
            }
        };
        self.nodes.insert(index, Track::new(node, item, part, true));
        Ok(())
    }

    /// Where the frame is about, and its `item` or `part` as far as the client knows it.
    fn told(&mut self, index: u32, event: &str) -> Result<Object, Unsupported> {
        let mut members = self.address(index);
        let Some(track) = self.nodes.get(&index) else {
            return Ok(members);
        };
        match event {
            events::ITEM_ADDED if !parts::is_part(&track.node) => {
                let node = track.node.clone();
                members.put_some("item", self.writer().item(node)?);
            }
            events::PART_ADDED if parts::is_part(&track.node) => {
                members.put_some("part", self.part_object(track.node.clone())?);
            }
            _ => {}
        }
        Ok(members)
    }

    fn part_object(&mut self, node: Node) -> Result<Option<Value>, Unsupported> {
        let mut written = Vec::new();
        parts::write(node, &mut written, &mut self.losses)?;
        Ok(written.pop())
    }

    /// Writes a message of the provider, also when it has no parts yet or lost all of them.
    pub(super) fn native_message(
        &mut self,
        message: Message,
        mut nodes: Vec<Node>,
    ) -> Result<Option<Object>, Unsupported> {
        let empty = nodes.is_empty();
        let native = message.native.as_ref();
        let layout = native.and_then(|native| native.layout(ORIGIN));
        let had = layout.is_some_and(|layout| layout.is_typed("content"));
        if empty {
            nodes.push(Node::new(Role::Assistant, Kind::Empty));
        }
        let mut object = self.writer().message(message, nodes)?;
        if let Some(object) = object.as_mut().filter(|_| empty && had) {
            object.put("content", Vec::<Value>::new());
        }
        Ok(object)
    }

    /// Writes an item of the provider. It can leave out the raw text of a thought that it streamed.
    pub(super) fn native_item(&mut self, node: Node) -> Result<Option<Object>, Unsupported> {
        let thinks = matches!(node.kind, Kind::Reasoning(_));
        let layout = node.layout(ORIGIN).filter(|_| thinks);
        let silent = layout.is_some_and(|layout| layout.get("content").is_none());
        let mut object = self.writer().item(node)?;
        if let Some(object) = object.as_mut().filter(|_| silent) {
            object.shift_remove("content");
        }
        Ok(object)
    }

    fn end_node(&mut self, index: u32, node: Node, event: &str) -> Result<Object, Unsupported> {
        if let Some(track) = self.nodes.get_mut(&index) {
            track.is_done = true;
            track.node = node.clone();
            if !parts::is_part(&node) {
                self.items[track.item].done = true;
            }
        }
        if self.changed {
            // The client still expects what the transform took away.
            self.close_thought(index);
            self.tell_words(index);
        }
        let mut members = self.address(index);
        if parts::is_part(&node) {
            if event == events::PART_DONE {
                members.put_some("part", self.part_object(node)?);
            }
        } else if event == events::ITEM_DONE {
            members.put_some("item", self.native_item(node)?);
        }
        Ok(members)
    }

    fn end_message(
        &mut self,
        id: MessageId,
        message: Message,
        event: &str,
    ) -> Result<Object, Unsupported> {
        let mut members = Map::new();
        let Some(item) = self.messages.get(&id).copied() else {
            return Ok(members);
        };
        self.items[item].done = true;
        members.put("output_index", self.items[item].at);
        if let Body::Message { message: held, .. } = &mut self.items[item].body {
            held.clone_from(&message);
        }
        if event == events::ITEM_DONE {
            let nodes = self.nodes_of(item);
            members.put_some("item", self.native_message(message, nodes)?);
        }
        Ok(members)
    }

    /// What a delta says in a frame of the provider.
    fn delta_members(&mut self, layout: &Layout, delta: Delta) -> Object {
        let mut members = Map::new();
        match delta {
            Delta::Text {
                text,
                logprobs,
                citations,
            } => {
                members.put("delta", text);
                if !logprobs.is_empty() {
                    members.put("logprobs", write_logprobs(logprobs));
                }
                let mut written = citations::write_all(citations, &mut self.losses);
                members.put_some("annotation", written.pop());
            }
            Delta::Reasoning { text, .. }
            | Delta::Arguments { text }
            | Delta::Transcript { text } => members.put("delta", text),
            Delta::Recording { data } => members.put("delta", data),
            Delta::Preview {
                index,
                source: Source::Inline { data },
                ..
            } => {
                let key = layout.name_of(&["b64_json"]).unwrap_or("partial_image_b64");
                members.put(key, write_base64(data, layout.spelling(key)));
                members.put("partial_image_index", index);
            }
            Delta::Opaque {
                data: Value::Object(data),
                ..
            } => members = data,
            Delta::ReasoningPartDone { .. }
            | Delta::Sealed { .. }
            | Delta::Signature { .. }
            | Delta::Generated { .. }
            | Delta::Summary { .. }
            | Delta::Preview { .. }
            | Delta::Opaque { .. } => {}
        }
        members
    }

    /// The words that a frame repeats.
    fn repeated(&self, index: u32, event: &str, layout: &Layout) -> Object {
        let mut members = Map::new();
        let Some(track) = self.nodes.get(&index) else {
            return members;
        };
        let (key, place) = match (event, words_of(event)) {
            (_, Some((words, true))) => (words.whole, words.place),
            (events::PART_ADDED | events::PART_DONE, _) => ("part", events::RAW_THOUGHT.place),
            (events::SUMMARY_ADDED | events::SUMMARY_DONE, _) => ("part", events::SUMMARY.place),
            _ => return members,
        };
        let part = match place {
            Place::Thought(surface) => raw_position(layout, events::position_of(surface)),
            _ => None,
        };
        let text = words(&track.node, place, part.unwrap_or(0) as u32).to_owned();
        if key == "part" {
            let mut part = Map::new();
            part.put("text", text);
            members.put(key, part);
        } else {
            members.put(key, text);
        }
        if let Kind::Text(text) = &track.node.kind
            && !text.logprobs.is_empty()
        {
            members.put("logprobs", write_logprobs(text.logprobs.clone()));
        }
        members
    }
}

fn index_of(event: &EventKind) -> Option<u32> {
    match event {
        EventKind::NodeStart { index, .. }
        | EventKind::NodeDelta { index, .. }
        | EventKind::NodeDone { index, .. }
        | EventKind::NodeAmend { index, .. } => Some(*index),
        EventKind::Echo { index } => *index,
        _ => None,
    }
}

/// A position that the provider wrote. It stays in the frame, because the encoder of any other
/// protocol counts on its own.
pub(super) fn raw_position(layout: &Layout, key: &str) -> Option<u64> {
    match layout.get(key)? {
        Slot::Raw(value) => value.as_u64(),
        _ => None,
    }
}
