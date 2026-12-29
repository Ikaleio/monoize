//! Writes a stream.
//!
//! A frame of this protocol goes back as it came, see [`super::stream_native`]. For every other
//! event this module writes the frames that a provider would have sent: an item starts, its parts
//! start, grow and end, the item ends, and the final object repeats all of it under the same ids.

use super::conversation::Border;
use super::events;
use super::repeats::missing;
use super::response::{self, Recipient};
use super::write::{ItemWriter, Receiver};
use super::{ORIGIN, echo, new_id, parts, typed};
use crate::urp::{
    BuiltinTool, EventKind, Head, Kind, Layout, Losses, Message, MessageId, Node, Phase,
    ReasoningSurface, Role, StreamEvent, Unsupported, Usage,
    codec::stream::take_deltas,
    codec::value::{Object, Put},
    codec::{Client, EncodeStream, WireFrame},
};
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::collections::HashMap;

#[derive(Debug)]
pub struct StreamEncoder {
    pub(super) recipient: Recipient,
    pub(super) controls: Object,
    pub(super) on_socket: bool,
    /// See [`Client::envelopes`].
    pub(super) envelopes: bool,
    pub(super) head: Head,
    /// The layout of the complete object, when the stream replays one of this protocol.
    pub(super) whole: Option<Layout>,
    pub(super) usage: Option<Usage>,
    pub(super) items: Vec<Item>,
    pub(super) nodes: HashMap<u32, Track>,
    pub(super) messages: HashMap<MessageId, usize>,
    /// Those of the messages of other protocols.
    pub(super) phases: HashMap<MessageId, Phase>,
    /// The indices of the next node and the next frame, as long as they are those of the provider.
    pub(super) next_node: u32,
    pub(super) next_frame: u64,
    /// Whether a transform has removed, added or changed one of them.
    pub(super) changed: bool,
    /// Whether the frames carry their type as an event name too.
    pub(super) named: bool,
    pub(super) losses: Losses,
    pub(super) frames: Vec<WireFrame>,
    /// The `sequence_number` of the next frame, and how many frames the provider did not count.
    pub(super) next: u64,
    pub(super) added: u64,
    pub(super) ended: bool,
}

/// An output item. Its position in the list of all items is the order in which they started.
#[derive(Debug)]
pub(super) struct Item {
    /// The `output_index`.
    pub at: u64,
    pub id: Option<String>,
    pub done: bool,
    /// A frame of this protocol announced it, and another one will end it.
    pub native: bool,
    pub body: Body,
}

#[derive(Debug)]
pub(super) enum Body {
    /// More than one only for a thought that arrives in several nodes.
    Nodes(Vec<u32>),
    Message {
        /// `None` for a message of this protocol, which keeps its parts together.
        border: Option<Border>,
        message: Message,
        nodes: Vec<u32>,
    },
    /// State of the node, which has no member for it.
    Carrier { of: u32, item: Object },
}

/// A node that the client knows.
#[derive(Debug)]
pub(super) struct Track {
    pub node: Node,
    pub item: usize,
    /// The `content_index`, or the position among the nodes of a thought.
    pub part: u64,
    /// A frame of this protocol announced the node, and others like it will end it.
    pub native: bool,
    pub is_done: bool,
    /// Whether an event has repeated all of its words.
    pub told: bool,
    /// The part of a thought that is open, and those that the client saw end.
    pub open: Option<OpenPart>,
    pub closed: Vec<(ReasoningSurface, u32)>,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct OpenPart {
    pub at: (ReasoningSurface, u32),
    /// Whether an event has repeated all of its words.
    pub told: bool,
    /// Whether an event has started it. Some providers only send the words.
    pub started: bool,
}

impl StreamEncoder {
    pub fn new(client: &Client<'_>) -> Self {
        Self {
            recipient: Recipient::new(client),
            controls: echo::controls(client.request),
            on_socket: client.on_socket,
            envelopes: client.envelopes,
            head: Head::default(),
            whole: None,
            usage: None,
            items: Vec::new(),
            nodes: HashMap::new(),
            messages: HashMap::new(),
            phases: HashMap::new(),
            next_node: 0,
            next_frame: 0,
            changed: false,
            named: true,
            losses: Losses::default(),
            frames: Vec::new(),
            next: 0,
            added: 0,
            ended: false,
        }
    }

    pub(super) fn writer(&mut self) -> ItemWriter<'_> {
        ItemWriter {
            receiver: Receiver::Client(self.envelopes.then_some(self.head.model.as_str())),
            losses: &mut self.losses,
        }
    }

    /// Adds a frame that the provider did not send.
    pub(super) fn emit(&mut self, event: &str, members: Object) {
        let name = format!("{}{event}", events::PREFIX);
        let mut data = typed(&name);
        data.extend(members);
        self.emit_as(name, data);
    }

    pub(super) fn emit_as(&mut self, name: String, mut data: Object) {
        data.put("sequence_number", self.next);
        self.next += 1;
        self.added += 1;
        self.frames.push(WireFrame {
            name: self.named.then_some(Cow::Owned(name)),
            data: Value::Object(data),
        });
    }

    pub(super) fn write(&mut self, event: EventKind) -> Result<(), Unsupported> {
        match event {
            EventKind::Start { head } => self.start(*head),
            EventKind::Progress { head } => self.learn(*head),
            EventKind::MessageStart { id, message } => self.open_own_message(id, *message)?,
            EventKind::MessageDone { id, message } => self.close_own_message(id, *message),
            EventKind::NodeStart { index, node } => self.open(index, *node)?,
            EventKind::NodeDelta { index, delta } => self.delta(index, delta),
            EventKind::NodeDone { index, node } => self.close(index, *node)?,
            EventKind::NodeAmend {
                index,
                citations,
                logprobs,
            } => {
                self.amend(index, &citations, logprobs);
                self.annotate(index, citations);
            }
            EventKind::Usage { usage } => self.usage = Some(*usage),
            EventKind::Done {
                messages,
                output,
                end,
            } => self.finish(messages, output, *end)?,
            EventKind::Error { error } => self.fail(*error)?,
            // Another protocol told these to its own clients.
            EventKind::Echo { .. } | EventKind::Opaque { .. } => {}
        }
        Ok(())
    }

    /// Keeps the first id, because the client has seen it.
    pub(super) fn learn(&mut self, head: Head) {
        let id = std::mem::take(&mut self.head.id);
        self.head = head;
        if !id.is_empty() {
            self.head.id = id;
        } else if self.head.id.is_empty() {
            self.head.id = new_id("resp");
        }
        self.head.created_at.get_or_insert_with(response::now);
        let layout = self.head.native.take();
        if let Some(layout) = layout.and_then(|native| native.into_layout(ORIGIN)) {
            self.whole = Some(layout);
        }
    }

    fn start(&mut self, head: Head) {
        self.learn(head);
        let layout = self.whole.as_ref();
        let (known, extra) = response::write_head(self.head.clone(), &self.recipient, layout);
        let mut body = match layout {
            Some(layout) => layout.clone().fill(known),
            None => {
                let mut body = self.controls.clone();
                body.extend(known);
                body
            }
        };
        for key in ["completed_at", "error", "incomplete_details", "usage"] {
            body.put(key, Value::Null);
        }
        body.put("status", "in_progress");
        body.put("output", Vec::<Value>::new());
        body.extend(extra);
        for event in ["created", "in_progress"] {
            let mut members = Map::new();
            members.put("response", body.clone());
            self.emit(event, members);
        }
    }

    /// The `output_index` of a new item, which is `wanted` as long as the output is that of the
    /// provider.
    pub(super) fn position(&self, wanted: Option<u64>) -> u64 {
        let is_free = |at: &u64| self.items.iter().all(|item| item.at != *at);
        wanted
            .filter(|at| !self.changed && is_free(at))
            .or_else(|| self.items.iter().map(|item| item.at + 1).max())
            .unwrap_or(0)
    }

    /// Notices when the nodes are no longer those of the provider.
    pub(super) fn count(&mut self, index: u32) {
        self.changed |= index != self.next_node;
        self.next_node = index.saturating_add(1);
    }

    pub(super) fn add_item(&mut self, id: String, body: Body) -> usize {
        let at = self.position(None);
        self.items.push(Item {
            at,
            id: Some(id),
            done: false,
            native: false,
            body,
        });
        self.items.len() - 1
    }

    pub(super) fn item_frame(&mut self, event: &str, item: usize, object: Object) {
        let mut members = Map::new();
        members.put("output_index", self.items[item].at);
        members.put("item", object);
        self.emit(event, members);
    }

    /// The members that say which node a frame is about.
    pub(super) fn address(&self, index: u32) -> Object {
        let mut members = Map::new();
        if let Some(track) = self.nodes.get(&index) {
            let item = &self.items[track.item];
            members.put_some("item_id", item.id.as_deref());
            members.put("output_index", item.at);
            if let Body::Message { .. } = item.body {
                members.put("content_index", track.part);
            }
        }
        members
    }

    pub(super) fn node_frame(&mut self, event: &str, index: u32, more: Object) {
        let mut members = self.address(index);
        members.extend(more);
        self.emit(event, members);
    }

    /// Whether the client gets the node. Content that the protocol cannot carry breaks the stream.
    fn admits(&mut self, node: &Node) -> Result<bool, Unsupported> {
        let foreign = node.layout(ORIGIN).is_none();
        let refused = match &node.kind {
            Kind::Empty => return Ok(false),
            // The image follows, and the client sees until then that the model draws.
            Kind::BuiltinCall(call) if foreign => {
                if call.tool == BuiltinTool::ToolSearch
                    && call.executor == crate::urp::Executor::Client
                {
                    return Ok(true);
                }
                return Ok(matches!(
                    call.tool,
                    BuiltinTool::ImageGeneration | BuiltinTool::WebSearch
                ));
            }
            Kind::BuiltinResult(_) if foreign => return Ok(false),
            Kind::Opaque(opaque) if opaque.origin == ORIGIN => false,
            Kind::Opaque(opaque) if opaque.notice => return Ok(false),
            Kind::Opaque(_) => true,
            Kind::Media(media) => media.generated.is_none() && foreign,
            _ => false,
        };
        match refused {
            true => Err(super::unsupported("this part of an answer")),
            false => Ok(true),
        }
    }

    pub(super) fn open(&mut self, index: u32, mut node: Node) -> Result<(), Unsupported> {
        self.count(index);
        if !self.admits(&node)? {
            return Ok(());
        }
        if matches!(node.kind, Kind::Compaction(_)) && node.layout(ORIGIN).is_none() {
            return Ok(());
        }
        let known = take_deltas(&mut node);
        if parts::is_part(&node) {
            let item = self.message_for(&node)?;
            let mut written = Vec::new();
            parts::write(node.clone(), &mut written, &mut self.losses)?;
            self.track(index, node, item);
            let mut members = Map::new();
            members.put_some("part", written.pop());
            self.node_frame(events::PART_ADDED, index, members);
        } else if let Some(item) = self.thought_before(&node) {
            self.track(index, node, item);
        } else {
            self.tear()?;
            if matches!(node.kind, Kind::ToolCall(_)) {
                self.carry(index, &mut node);
            }
            self.open_item(index, node)?;
        }
        for delta in known {
            self.delta(index, delta);
        }
        Ok(())
    }

    pub(super) fn track(&mut self, index: u32, node: Node, item: usize) {
        let mut part = 0;
        if let Body::Message { nodes, .. } | Body::Nodes(nodes) = &mut self.items[item].body {
            part = nodes.len() as u64;
            nodes.push(index);
        }
        let track = Track::new(node, item, part, false);
        self.nodes.insert(index, track);
    }

    pub(super) fn close(&mut self, index: u32, mut node: Node) -> Result<(), Unsupported> {
        let Some(track) = self.nodes.get(&index) else {
            return match node.kind {
                Kind::BuiltinResult(result) if result.tool == BuiltinTool::WebSearch => {
                    self.search_result(result)
                }
                _ => self.close_compaction(index, node),
            };
        };
        for delta in missing(&track.node, &mut node).unwrap_or_default() {
            self.delta(index, delta);
        }
        self.close_thought(index);
        let Some(track) = self.nodes.get_mut(&index) else {
            return Ok(());
        };
        let item = track.item;
        node.id.clone_from(&track.node.id);
        if let (Kind::ToolCall(held), Kind::ToolCall(call)) = (&track.node.kind, &mut node.kind) {
            call.call_id.clone_from(&held.call_id);
        }
        let signature = node.signature.take_if(|_| parts::is_part(&track.node));
        let waits = matches!(node.kind, Kind::Reasoning(_)) && node.layout(ORIGIN).is_none();
        if super::search::separate(&node) {
            track.node = node;
            return Ok(());
        }
        track.is_done = true;
        track.node = node;
        if !matches!(self.items[item].body, Body::Message { .. }) {
            // Another node can still bring the state of the thought. The next item ends it.
            return if waits { Ok(()) } else { self.close_item(item) };
        }
        self.close_part(index)?;
        if let Some(signature) = signature {
            // The state belongs right behind the part, so nothing can join this message.
            if let Body::Message {
                border: Some(_), ..
            } = self.items[item].body
            {
                self.close_message(item, Some("completed"));
            }
            let mut holder = Node::new(Role::Assistant, Kind::Empty);
            holder.signature = Some(signature);
            self.carry(index, &mut holder);
        }
        Ok(())
    }
}

impl Track {
    pub fn new(node: Node, item: usize, part: u64, native: bool) -> Self {
        Self {
            node,
            item,
            part,
            native,
            is_done: false,
            told: false,
            open: None,
            closed: Vec::new(),
        }
    }
}

impl EncodeStream for StreamEncoder {
    fn push(&mut self, events: Vec<StreamEvent>) -> Vec<WireFrame> {
        let mut events = events.into_iter().peekable();
        while let Some(StreamEvent { frame, kind }) = events.next() {
            let mut group = vec![kind];
            let Some(frame) = frame else {
                self.push_group(None, group);
                continue;
            };
            let same = |event: &StreamEvent| {
                event
                    .frame
                    .as_ref()
                    .is_some_and(|other| other.seq == frame.seq)
            };
            while let Some(event) = events.next_if(same) {
                group.push(event.kind);
            }
            self.push_group(Some(frame), group);
        }
        std::mem::take(&mut self.frames)
    }
}
