//! Reads a stream.
//!
//! An output item is a node, or a message whose parts are nodes. The provider tells each of them
//! three times: in pieces, in the events that end it, and in the final object. A frame that adds
//! nothing becomes an echo. What a later telling adds goes out as a delta before the node ends.

use super::events::{self, Place, Words, words_of};
use super::items::{self, Item as Told, Side};
use super::repeats::{is_same, missing, rest, words};
use super::response::read_head;
use super::{ORIGIN, citations, error, media, parts};
use crate::urp::{
    BuiltinCall, BuiltinTool, Delta, EventKind, Executor, Head, Kind, Message, MessageId, Node,
    Reader, Reasoning, ReasoningSurface, Refusal, Role, StreamEvent, Text, TokenLogprob,
    codec::DecodeStream,
    codec::openai::logprobs,
    codec::stream::{Assembly, take_deltas},
    codec::value::{Object, exactly, is_filled, small, string},
};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

#[derive(Debug, Default)]
pub struct StreamDecoder {
    pub(super) assembly: Assembly,
    pub(super) head: Head,
    /// By `output_index`.
    pub(super) items: BTreeMap<u64, Item>,
    /// The client told the provider to drop unfinished items, so the final output is all there is.
    pub(super) discards: bool,
}

#[derive(Debug)]
pub(super) struct Item {
    id: Option<String>,
    call_id: Option<String>,
    pub open: bool,
    pub body: Body,
}

#[derive(Debug)]
pub(super) enum Body {
    Node(u32),
    Message {
        id: MessageId,
        agent: Option<String>,
        /// By `content_index`.
        parts: BTreeMap<u64, u32>,
    },
}

/// Members of a frame that say what it is about, and not what it says.
const ENVELOPE: [&str; 5] = [
    "type",
    "output_index",
    "item_id",
    "sequence_number",
    "agent",
];

impl StreamDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads one frame. `false` leaves it untouched.
    fn read(&mut self, event: &str, frame: &mut Reader) -> bool {
        if let Some((words, whole)) = words_of(event) {
            return match whole {
                true => self.read_whole(words, frame),
                false => self.read_piece(words, frame),
            };
        }
        match event {
            "created" | "queued" | "in_progress" => self.read_start(frame),
            "completed" | "incomplete" | "failed" | "cancelled" => self.read_final(event, frame),
            events::ITEM_ADDED => self.read_item(frame, false),
            events::ITEM_DONE => self.read_item(frame, true),
            events::PART_ADDED => self.read_part(frame, false),
            events::PART_DONE => self.read_part(frame, true),
            events::SUMMARY_ADDED => self.read_thought(ReasoningSurface::Summary, frame, false),
            events::SUMMARY_DONE => self.read_thought(ReasoningSurface::Summary, frame, true),
            events::ANNOTATION => self.read_annotation(frame),
            events::PREVIEW | "image_generation.partial_image" => self.read_preview(frame),
            "image_generation.completed" => self.read_image(frame),
            events::RECORDING | events::TRANSCRIPT => self.read_sound(event, frame),
            _ => false,
        }
    }

    fn read_start(&mut self, frame: &mut Reader) -> bool {
        let Some(head) = frame.object("response", read_head) else {
            return false;
        };
        self.learn(head);
        self.assembly.head(self.head.clone());
        true
    }

    /// Keeps what an earlier head said and this one leaves out.
    pub(super) fn learn(&mut self, head: Head) {
        let known = &mut self.head;
        if !head.id.is_empty() {
            known.id = head.id;
        }
        if !head.model.is_empty() {
            known.model = head.model;
        }
        known.created_at = head.created_at.or(known.created_at);
    }

    /// Some relays leave out the first event.
    pub(super) fn start(&mut self) {
        if !self.assembly.has_started() {
            self.assembly.head(self.head.clone());
        }
    }

    /// The key of the item that a frame names. A frame that names none is about the last one.
    fn find(&self, frame: &Reader) -> Option<u64> {
        let index = frame.peek("output_index").and_then(Value::as_u64);
        if let Some(index) = index {
            return self.items.contains_key(&index).then_some(index);
        }
        let named = |key| frame.peek(key).and_then(Value::as_str);
        let (id, call_id) = (named("item_id"), named("call_id"));
        if id.is_none() && call_id.is_none() {
            let (key, item) = self.items.last_key_value()?;
            return item.open.then_some(*key);
        }
        self.find_id(id, call_id)
    }

    pub(super) fn find_id(&self, id: Option<&str>, call_id: Option<&str>) -> Option<u64> {
        let same =
            |known: &Option<String>, id: Option<&str>| id.is_some() && known.as_deref() == id;
        let item = |(_, item): &(&u64, &Item)| same(&item.id, id) || same(&item.call_id, call_id);
        self.items.iter().find(item).map(|(key, _)| *key)
    }

    /// The key for an item that no frame announced.
    pub(super) fn free_key(&self, frame: &Reader) -> u64 {
        let next = self.items.last_key_value().map_or(0, |(key, _)| key + 1);
        let index = frame.peek("output_index").and_then(Value::as_u64);
        index
            .filter(|index| !self.items.contains_key(index))
            .unwrap_or(next)
    }

    /// Takes the id of the item, unless it disagrees with what is known. The positions stay in the
    /// frame, and the encoder replaces them when the output has changed.
    fn take_address(&self, key: u64, frame: &mut Reader) {
        let id = self.items.get(&key).and_then(|item| item.id.as_deref());
        if let Some(id) = id {
            let _ = frame.take("item_id", exactly(id));
        }
    }

    /// Starts an item with what is known so far.
    fn open_item(&mut self, key: u64, told: Told) {
        self.start();
        let (id, call_id, body) = match told {
            Told::Node(node) => {
                let (id, call_id) = (node.id.clone(), call_id(&node.kind));
                (id, call_id, Body::Node(self.assembly.open(*node)))
            }
            Told::Message(message, nodes) => {
                let agent = nodes.iter().find_map(|node| node.agent.clone());
                let native = message.id.clone();
                let id = self.assembly.open_message(*message);
                let mut parts = BTreeMap::new();
                for (index, mut node) in (0..).zip(nodes) {
                    if node.kind != Kind::Empty {
                        node.msg = Some(id);
                        parts.insert(index, self.assembly.open(node));
                    }
                }
                (native, None, Body::Message { id, agent, parts })
            }
        };
        let item = Item {
            id,
            call_id,
            open: true,
            body,
        };
        self.items.insert(key, item);
    }

    fn read_item(&mut self, frame: &mut Reader, done: bool) -> bool {
        let Some(item) = frame.peek("item").filter(|item| item.is_object()) else {
            return false;
        };
        let named = |key: &str| item.get(key).and_then(Value::as_str);
        let known = match frame.peek("output_index") {
            Some(_) => self.find(frame),
            None => self.find_id(named("id"), named("call_id")),
        };
        // A second announcement of an item says nothing that URP could hold.
        if known.is_some_and(|key| !done || !self.items[&key].open) {
            return false;
        }
        let speaker = item.pointer("/agent/agent_name").and_then(Value::as_str);
        let speaker = speaker.map(str::to_owned);
        let key = known.unwrap_or_else(|| self.free_key(frame));
        self.take_address(key, frame);
        let Some(told) = frame.take("item", |item| Ok(items::read(item, Side::Output))) else {
            return false;
        };
        match (known, done) {
            (_, false) => self.open_item(key, told),
            (None, true) => self.tell_item(key, told),
            (Some(_), true) => self.close_item(key, told),
        }
        if let Some(Item {
            body: Body::Message { agent, .. },
            ..
        }) = self.items.get_mut(&key)
        {
            *agent = speaker;
        }
        true
    }

    /// Streams an item that arrives whole.
    pub(super) fn tell_item(&mut self, key: u64, told: Told) {
        match told {
            Told::Node(node) => {
                let whole = node.clone();
                let mut node = *node;
                let deltas = take_deltas(&mut node);
                self.open_item(key, Told::Node(Box::new(node)));
                if let Body::Node(index) = self.items[&key].body {
                    for delta in deltas {
                        self.assembly.delta(index, delta);
                    }
                }
                self.close_item(key, Told::Node(whole));
            }
            Told::Message(message, nodes) => {
                self.open_item(key, Told::Message(message.clone(), Vec::new()));
                self.close_item(key, Told::Message(message, nodes));
            }
        }
    }

    /// Ends an item with its complete form.
    pub(super) fn close_item(&mut self, key: u64, told: Told) {
        let Some(item) = self.items.get_mut(&key) else {
            return;
        };
        item.open = false;
        match (&item.body, told) {
            (Body::Node(index), Told::Node(node)) => {
                let index = *index;
                self.close_node(index, *node);
            }
            (Body::Message { id, .. }, Told::Message(message, nodes)) => {
                let id = *id;
                for (index, node) in (0..).zip(nodes) {
                    if node.kind != Kind::Empty {
                        self.close_part(key, index, node);
                    }
                }
                self.assembly.close_message(id, Some(*message));
            }
            (Body::Node(index), _) => self.assembly.close(*index, None),
            (Body::Message { id, .. }, _) => self.assembly.close_message(*id, None),
        }
    }

    fn close_node(&mut self, index: u32, mut whole: Node) {
        let deltas = missing(self.assembly.node(index), &mut whole);
        if self.assembly.is_open(index) {
            let known = deltas.is_some();
            for delta in deltas.unwrap_or_default() {
                self.assembly.delta(index, delta);
            }
            self.assembly.close(index, known.then_some(whole));
            return;
        }
        for delta in deltas.unwrap_or_default() {
            if let Delta::Text {
                text,
                logprobs,
                citations,
            } = delta
                && text.is_empty()
            {
                self.assembly.amend(index, citations, logprobs);
            }
        }
    }

    fn close_part(&mut self, key: u64, at: u64, mut whole: Node) {
        let index = match self.part(key, at) {
            Some(index) => index,
            None => {
                let mut node = whole.clone();
                let deltas = take_deltas(&mut node);
                let Some(index) = self.open_part(key, at, node) else {
                    return;
                };
                for delta in deltas {
                    self.assembly.delta(index, delta);
                }
                index
            }
        };
        whole.msg = self.assembly.node(index).msg;
        self.close_node(index, whole);
    }

    fn part(&self, key: u64, at: u64) -> Option<u32> {
        match &self.items.get(&key)?.body {
            Body::Message { parts, .. } => parts.get(&at).copied(),
            Body::Node(_) => None,
        }
    }

    fn open_part(&mut self, key: u64, at: u64, mut node: Node) -> Option<u32> {
        let Body::Message { id, agent, parts } = &mut self.items.get_mut(&key)?.body else {
            return None;
        };
        node.msg = Some(*id);
        if node.agent.is_none() {
            node.agent.clone_from(agent);
        }
        let index = self.assembly.open(node);
        parts.insert(at, index);
        Some(index)
    }

    /// Finds the open item of a frame, or starts one that no frame announced.
    fn item_for(
        &mut self,
        frame: &Reader,
        implied: impl FnOnce(Option<String>) -> Told,
    ) -> Option<u64> {
        if let Some(key) = self.find(frame) {
            return self.items[&key].open.then_some(key);
        }
        let id = frame.peek("item_id").and_then(Value::as_str);
        let told = implied(id.map(str::to_owned));
        let key = self.free_key(frame);
        self.open_item(key, told);
        Some(key)
    }

    /// Finds the part of a message that a frame is about, or starts it with `kind`.
    fn part_for(&mut self, frame: &mut Reader, kind: Kind) -> Option<u32> {
        let key = self.item_for(frame, implied_message)?;
        let index = match &self.items[&key].body {
            Body::Node(index) => {
                let held = &self.assembly.node(*index).kind;
                let same = std::mem::discriminant(held) == std::mem::discriminant(&kind);
                return same.then_some(*index);
            }
            Body::Message { parts, .. } => {
                let last = parts.last_key_value().map_or(0, |(at, _)| *at);
                let at = position(frame, "content_index").unwrap_or(last);
                (at, parts.get(&at).copied())
            }
        };
        let (at, known) = index;
        let index = match known {
            Some(index) => index,
            None => self.open_part(key, at, Node::new(Role::Assistant, kind))?,
        };
        if !self.assembly.is_open(index) {
            return None;
        }
        self.take_address(key, frame);
        Some(index)
    }

    fn thought_for(&mut self, frame: &mut Reader, at: &str) -> Option<(u32, u32)> {
        let key = self.item_for(frame, implied_thought)?;
        let Body::Node(index) = self.items[&key].body else {
            return None;
        };
        if !matches!(self.assembly.node(index).kind, Kind::Reasoning(_)) {
            return None;
        }
        self.take_address(key, frame);
        let part = position(frame, at).and_then(|part| u32::try_from(part).ok());
        Some((index, part.unwrap_or(0)))
    }

    /// The node and the part of it that the words of a frame belong to.
    fn words_for(&mut self, place: Place, frame: &mut Reader) -> Option<(u32, u32)> {
        match place {
            Place::Text => {
                let kind = Kind::Text(Text::default());
                Some((self.part_for(frame, kind)?, 0))
            }
            Place::Refusal => {
                let kind = Kind::Refusal(Refusal::default());
                Some((self.part_for(frame, kind)?, 0))
            }
            Place::Thought(surface) => self.thought_for(frame, events::position_of(surface)),
            Place::Arguments => {
                let key = self.find(frame)?;
                let Body::Node(index) = self.items[&key].body else {
                    return None;
                };
                let calls = events::arguments_of(&self.assembly.node(index).kind).is_some();
                if !calls || !self.assembly.is_open(index) {
                    return None;
                }
                self.take_address(key, frame);
                Some((index, 0))
            }
        }
    }

    fn read_piece(&mut self, words: Words, frame: &mut Reader) -> bool {
        if !frame.peek("delta").is_some_and(Value::is_string) {
            return false;
        }
        let Some((index, part)) = self.words_for(words.place, frame) else {
            return false;
        };
        let text = frame.take("delta", string).unwrap_or_default();
        let logprobs = logprobs(frame, "logprobs");
        self.add_words(index, words.place, part, text, logprobs);
        true
    }

    fn add_words(
        &mut self,
        index: u32,
        place: Place,
        part: u32,
        text: String,
        logprobs: Vec<TokenLogprob>,
    ) {
        let delta = match place {
            Place::Text | Place::Refusal => Delta::Text {
                text,
                logprobs,
                citations: Vec::new(),
            },
            Place::Thought(surface) => Delta::Reasoning {
                surface,
                part,
                text,
                logprobs,
            },
            Place::Arguments => Delta::Arguments { text },
        };
        self.assembly.delta(index, delta);
    }

    fn read_whole(&mut self, words: Words, frame: &mut Reader) -> bool {
        if !frame.peek(words.whole).is_some_and(Value::is_string) {
            return false;
        }
        let Some((index, part)) = self.words_for(words.place, frame) else {
            return false;
        };
        self.catch_up(index, words.place, part, frame, words.whole);
        let scores = logprobs(frame, "logprobs");
        if let Kind::Text(text) = &self.assembly.node(index).kind
            && let Some(more) = scores.get(text.logprobs.len()..)
            && !more.is_empty()
        {
            self.assembly.amend(index, Vec::new(), more.to_vec());
        }
        self.assembly.push(EventKind::Echo { index: Some(index) });
        true
    }

    /// Takes the member `key`, which repeats words, and adds those that are new. Different words
    /// stay in the frame.
    fn catch_up(&mut self, index: u32, place: Place, part: u32, frame: &mut Reader, key: &str) {
        let held = words(self.assembly.node(index), place, part);
        let mut more = None;
        let _ = frame.take(key, |value| {
            let whole = value.as_str().unwrap_or_default();
            more = rest(held, whole);
            (more.is_some() || is_same(held, whole))
                .then_some(())
                .ok_or(value)
        });
        if let Some(text) = more {
            self.add_words(index, place, part, text, Vec::new());
        }
    }

    fn read_part(&mut self, frame: &mut Reader, done: bool) -> bool {
        let Some(part) = frame.peek("part").filter(|part| part.is_object()) else {
            return false;
        };
        let raw = part
            .get("type")
            .is_some_and(|kind| kind == "reasoning_text");
        let known = self.find(frame);
        let thinks = known.is_some_and(|key| match self.items[&key].body {
            Body::Node(index) => matches!(self.assembly.node(index).kind, Kind::Reasoning(_)),
            Body::Message { .. } => false,
        });
        if thinks || (raw && known.is_none()) {
            return self.read_thought(ReasoningSurface::Text, frame, done);
        }
        let Some(key) = self.item_for(frame, implied_message) else {
            return false;
        };
        let at = position(frame, "content_index").unwrap_or(0);
        let told = self.part(key, at);
        if !matches!(self.items[&key].body, Body::Message { .. }) || (told.is_some() && !done) {
            return false;
        }
        self.take_address(key, frame);
        let Some(node) = frame.take("part", |part| Ok(parts::read(part, &Role::Assistant))) else {
            return false;
        };
        match done {
            true => self.close_part(key, at, node),
            false => {
                self.open_part(key, at, node);
            }
        }
        true
    }

    /// Reads the start or the end of a part of a thought.
    fn read_thought(&mut self, surface: ReasoningSurface, frame: &mut Reader, done: bool) -> bool {
        if !frame.peek("part").is_some_and(Value::is_object) {
            return false;
        }
        let Some((index, part)) = self.thought_for(frame, events::position_of(surface)) else {
            return false;
        };
        let place = Place::Thought(surface);
        frame.object("part", |object| {
            self.catch_up(index, place, part, object, "text")
        });
        match done {
            true => {
                self.assembly
                    .delta(index, Delta::ReasoningPartDone { surface, part });
            }
            // An empty text opens the part.
            false if words(self.assembly.node(index), place, part).is_empty() => {
                self.add_words(index, place, part, String::new(), Vec::new());
            }
            false => {}
        }
        self.assembly.push(EventKind::Echo { index: Some(index) });
        true
    }

    fn read_annotation(&mut self, frame: &mut Reader) -> bool {
        if !frame.peek("annotation").is_some_and(Value::is_object) {
            return false;
        }
        let Some(index) = self.part_for(frame, Kind::Text(Text::default())) else {
            return false;
        };
        let length = words(self.assembly.node(index), Place::Text, 0)
            .chars()
            .count();
        let citation = frame.take("annotation", |value| citations::read(value, length as u64));
        self.assembly
            .amend(index, citation.into_iter().collect(), Vec::new());
        true
    }

    fn read_preview(&mut self, frame: &mut Reader) -> bool {
        const BYTES: [&str; 2] = ["partial_image_b64", "b64_json"];
        if !BYTES.iter().any(|key| is_filled(frame.peek(key))) {
            return false;
        }
        let Some(item) = self.item_for(frame, implied_image) else {
            return false;
        };
        let Body::Node(index) = self.items[&item].body else {
            return false;
        };
        self.take_address(item, frame);
        if let Some((source, media_type)) = media::read_preview(frame, &BYTES) {
            let delta = Delta::Preview {
                index: frame.take("partial_image_index", small).unwrap_or(0),
                source,
                media_type,
            };
            self.assembly.delta(index, delta);
        }
        true
    }

    /// Reads an image that a relay sends the way of the Images API, without an output item.
    fn read_image(&mut self, frame: &mut Reader) -> bool {
        let Some(image) = media::read_image(frame, "b64_json") else {
            return false;
        };
        let mut node = Node::new(Role::Assistant, Kind::Media(Box::new(image)));
        node.id = frame.take("id", string);
        let open = self.items.iter().find_map(|(key, item)| match item.body {
            Body::Node(index) if item.open => {
                let kind = &self.assembly.node(index).kind;
                matches!(kind, Kind::BuiltinCall(call) if call.tool == BuiltinTool::ImageGeneration)
                    .then_some(*key)
            }
            _ => None,
        });
        let told = Told::Node(Box::new(node));
        match open {
            Some(key) => self.close_item(key, told),
            None => {
                let key = self.free_key(frame);
                self.tell_item(key, told);
            }
        }
        true
    }

    /// Reads a piece of a recording or of its words, when the frame names the part it belongs to.
    fn read_sound(&mut self, event: &str, frame: &mut Reader) -> bool {
        let named = frame.peek("output_index").is_some() || frame.peek("item_id").is_some();
        if !named || !frame.peek("delta").is_some_and(Value::is_string) {
            return false;
        }
        let Some(index) = self.part_for(frame, Kind::Media(Box::new(media::silence()))) else {
            return false;
        };
        let text = frame.take("delta", string).unwrap_or_default();
        let delta = match event {
            events::TRANSCRIPT => Delta::Transcript { text },
            _ => Delta::Recording { data: text },
        };
        self.assembly.delta(index, delta);
        true
    }

    /// Reads progress of an item that only this protocol can express. An event that is about no
    /// open node stays whole.
    fn read_other(
        &mut self,
        given: Option<&str>,
        name: String,
        object: Object,
    ) -> Vec<StreamEvent> {
        let origin = ORIGIN;
        let keys: Vec<String> = object.keys().cloned().collect();
        let named = object.contains_key("output_index") || object.contains_key("item_id");
        let mut frame = Reader::new(object);
        let item = self.find(&frame).filter(|_| named);
        let node = item.and_then(|key| match self.items[&key].body {
            Body::Node(index) if self.assembly.is_open(index) => Some((key, index)),
            _ => None,
        });
        let Some((key, index)) = node else {
            let data = frame.into_object().map_or(Value::Null, Value::Object);
            let kind = EventKind::Opaque { origin, name, data };
            self.assembly.push(kind);
            return self.assembly.take(ORIGIN, given, None);
        };
        self.take_address(key, &mut frame);
        let mut data = Map::new();
        for key in keys {
            if ENVELOPE.contains(&key.as_str()) {
                continue;
            }
            if let Some(value) = frame.take(&key, Ok) {
                data.insert(key, value);
            }
        }
        let data = Value::Object(data);
        let delta = Delta::Opaque {
            origin,
            name: name.clone(),
            data,
        };
        self.assembly.delta(index, delta);
        self.assembly.take(ORIGIN, given, Some(frame.finish()))
    }
}

impl DecodeStream for StreamDecoder {
    fn push(&mut self, given: Option<&str>, data: Value) -> Vec<StreamEvent> {
        if self.assembly.has_ended() {
            return Vec::new();
        }
        let kind = data.get("type").and_then(Value::as_str);
        let named = given.filter(|name| *name != "message");
        let name = kind.or(named).unwrap_or_default().to_owned();
        match name.as_str() {
            // What the gateway sent on behalf of the client.
            "response.interrupt" => {
                self.discards = data["mode"] == "discard_partial_items";
                return Vec::new();
            }
            "response.interrupt.failed" => {
                self.discards = false;
                return Vec::new();
            }
            _ => {}
        }
        let object = match data {
            Value::Object(object) => object,
            data => {
                self.assembly.push(EventKind::Opaque {
                    origin: ORIGIN,
                    name,
                    data,
                });
                return self.assembly.take(ORIGIN, given, None);
            }
        };
        let broke = name == "error" || (name.is_empty() && object.contains_key("error"));
        let mut frame = Reader::new(object);
        if broke {
            let error = error::read_frame(&mut frame);
            self.assembly.error(error);
        } else {
            let event = name.strip_prefix(events::PREFIX).unwrap_or(&name);
            if !self.read(event, &mut frame) {
                let object = frame.into_object().unwrap_or_default();
                return self.read_other(given, name, object);
            }
        }
        self.assembly.take(ORIGIN, given, Some(frame.finish()))
    }

    fn finish(&mut self) -> Vec<StreamEvent> {
        self.assembly.disconnected()
    }
}

fn position(frame: &Reader, key: &str) -> Option<u64> {
    frame.peek(key).and_then(Value::as_u64)
}

pub(super) fn call_id(kind: &Kind) -> Option<String> {
    match kind {
        Kind::ToolCall(call) => call.call_id.clone(),
        Kind::BuiltinCall(call) => call.call_id.clone(),
        _ => None,
    }
}

fn implied_message(id: Option<String>) -> Told {
    let message = Message {
        id,
        ..Message::default()
    };
    Told::Message(Box::new(message), Vec::new())
}

fn implied(id: Option<String>, kind: Kind) -> Told {
    let mut node = Node::new(Role::Assistant, kind);
    node.id = id;
    Told::Node(Box::new(node))
}

fn implied_thought(id: Option<String>) -> Told {
    implied(id, Kind::Reasoning(Reasoning::default()))
}

fn implied_image(id: Option<String>) -> Told {
    let call = BuiltinCall {
        tool: BuiltinTool::ImageGeneration,
        search: None,
        executor: Executor::Provider,
        call_id: None,
        name: None,
        server: None,
        arguments: None,
        is_error: false,
        caller: None,
    };
    implied(id, Kind::BuiltinCall(call))
}
