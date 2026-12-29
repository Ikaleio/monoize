//! Reads a stream.
//!
//! The deltas of all frames are pieces of one message object. Each member becomes the nodes that it
//! would be in a complete message, however the pieces alternate.
//!
//! No frame of the protocol says that the stream is complete. It is when the connection closes
//! after a finish reason, because the counts come after that reason.

use super::reasoning::{Chain, DETAILS, STATES, WORDS};
use super::response::{ending, finish_of, read_usage};
use super::stream_calls::Calls;
use super::{ORIGIN, citations, content, errors, message, reasoning, seen};
use crate::urp::{
    ApiError, Delta, EventKind, Generated, Head, Kind, Layout, Message, MessageId, Node, Phase,
    Reader, Reasoning, ReasoningSurface, Role, Slot, Source, Spelling, StreamEvent, Tier,
    TokenLogprob, Usage,
    codec::DecodeStream,
    codec::media::base64,
    codec::openai::logprobs,
    codec::stream::{Assembly, take_deltas},
    codec::value::{filled, sealed, signed, string},
};
use serde_json::Value;

#[derive(Debug, Default)]
pub struct StreamDecoder {
    assembly: Assembly,
    id: String,
    model: String,
    message: Option<MessageId>,
    /// Every node with the place of its member in a message.
    nodes: Vec<(Member, u32)>,
    /// The thought in the words and state members.
    thought: Option<u32>,
    entries: Vec<Entry>,
    chain: Chain,
    /// The latest part of `content`.
    content: Option<u32>,
    refusal: Option<u32>,
    audio: Option<u32>,
    calls: Calls,
    finish: Option<String>,
    usage: Option<Usage>,
    tier: Option<Tier>,
}

/// The members of a message in the order of their nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Member {
    Thought,
    Entry,
    Content,
    Refusal,
    Images,
    Audio,
    Calls,
}

/// An entry of `reasoning_details`, whose pieces repeat its names.
#[derive(Debug)]
struct Entry {
    node: u32,
    kind: Option<String>,
    id: Option<String>,
    index: Option<u64>,
}

impl StreamDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    fn read_frame(&mut self, frame: &mut Reader) {
        self.read_head(frame);
        let _ = frame.list("choices", |value| {
            let first = value.get("index").and_then(Value::as_u64).unwrap_or(0) == 0;
            match value {
                Value::Object(choice) if first => {
                    let mut choice = Reader::new(choice);
                    self.read_choice(&mut choice);
                    Ok(((), Slot::Object(choice.finish())))
                }
                // Only the first answer has a place, see `Request::candidates`.
                other => Err(other),
            }
        });
        let tier = seen(frame, "service_tier").map(|name| Tier::read(ORIGIN, name));
        self.tier = tier.or(self.tier.take());
        if self.assembly.has_ended() {
            return;
        }
        if let Some(usage) = read_usage(frame) {
            self.usage = Some(usage.clone());
            self.assembly.push(EventKind::Usage {
                usage: Box::new(usage),
            });
        }
        if let Some(error) = errors::read(frame) {
            self.assembly.error(error);
        } else if self.finish.as_deref() == Some(errors::FINISH) {
            self.assembly.error(ApiError {
                message: Some("the upstream broke the answer off".to_owned()),
                ..ApiError::default()
            });
        }
    }

    /// The names stand in every frame. Some providers leave them empty in the first one.
    fn read_head(&mut self, frame: &mut Reader) {
        let id = seen(frame, "id").filter(|_| self.id.is_empty());
        let model = seen(frame, "model").filter(|model| *model != self.model);
        if self.assembly.has_started() && id.is_none() && model.is_none() {
            return;
        }
        if let Some(id) = id {
            self.id = id.to_owned();
        }
        if let Some(model) = model {
            self.model = model.to_owned();
        }
        self.assembly.head(Head {
            id: self.id.clone(),
            model: self.model.clone(),
            created_at: frame.peek("created").and_then(Value::as_i64),
            ..Head::default()
        });
    }

    fn read_choice(&mut self, choice: &mut Reader) {
        let mut scores = Vec::new();
        let mut thought_scores = Vec::new();
        let speaks = |key: &str| {
            let delta = choice.peek("delta").and_then(|delta| delta.get(key));
            delta.is_some_and(|text| text.as_str().is_some_and(|text| !text.is_empty()))
        };
        let refuses = speaks("refusal");
        let thinks = self.thought.is_some() || WORDS.into_iter().any(speaks);
        if refuses || speaks("content") || self.text().is_some() {
            let key = if refuses { "refusal" } else { "content" };
            choice.group("logprobs", |held| scores = logprobs(held, key));
        }
        if thinks {
            choice.group("reasoning_logprobs", |held| {
                thought_scores = logprobs(held, "content");
            });
        }
        let message = match self.message {
            Some(message) => message,
            None => {
                let phase = choice.peek("delta").and_then(|delta| delta.get("phase"));
                let phase = phase
                    .and_then(Value::as_str)
                    .filter(|name| !name.is_empty());
                let message = self.assembly.open_message(Message {
                    phase: phase.map(|name| Phase::from(name.to_owned())),
                    ..Message::default()
                });
                self.message = Some(message);
                message
            }
        };
        choice.object("delta", |delta| {
            self.read_thoughts(delta, message, thought_scores);
            let scores = self.read_content(delta, message, scores);
            self.read_refusal(delta, message, scores);
            for node in message::images(delta) {
                self.whole(Member::Images, message, node);
            }
            self.read_audio(delta, message);
            // A call ends the text before it, so that a client can show the text as complete. Words
            // that still follow are another text.
            if let Some(text) = self.text().filter(|_| Calls::is_in(delta)) {
                self.assembly.close(text, None);
            }
            let mut started = Vec::new();
            self.calls
                .read(delta, message, &mut self.assembly, &mut started);
            let calls = started.into_iter().map(|node| (Member::Calls, node));
            self.nodes.extend(calls);
        });
        if self.nodes.is_empty() && choice.peek("message").is_some_and(Value::is_object) {
            self.read_whole_message(choice, message);
        }
        if let Some(reason) = seen(choice, "finish_reason") {
            self.finish = Some(reason.to_owned());
        }
        if let Some(error) = errors::read(choice) {
            self.assembly.error(error);
        }
    }

    /// Some providers answer a stream with one frame that holds a complete message.
    fn read_whole_message(&mut self, choice: &mut Reader, id: MessageId) {
        let nodes = choice.object("message", |message| {
            message::read(message, &Role::Assistant)
        });
        for node in nodes.unwrap_or_default() {
            self.whole(Member::Content, id, node);
        }
    }

    fn open(&mut self, member: Member, message: MessageId, mut node: Node) -> u32 {
        node.msg = Some(message);
        let deltas = take_deltas(&mut node);
        let index = self.assembly.open(node);
        self.nodes.push((member, index));
        self.extend(index, deltas);
        index
    }

    fn whole(&mut self, member: Member, message: MessageId, node: Node) {
        let index = self.open(member, message, node);
        self.assembly.close(index, None);
    }

    /// The pieces of one text continue each other.
    fn extend(&mut self, index: u32, deltas: Vec<Delta>) {
        for mut delta in deltas {
            if let Delta::Reasoning { part, .. } = &mut delta {
                *part = 0;
            }
            if let Delta::Sealed { complete, .. } = &mut delta {
                *complete = false;
            }
            let empty = matches!(&delta, Delta::Text { text, logprobs, citations }
                if text.is_empty() && logprobs.is_empty() && citations.is_empty());
            if !empty {
                self.assembly.delta(index, delta);
            }
        }
    }

    fn read_thoughts(
        &mut self,
        delta: &mut Reader,
        message: MessageId,
        logprobs: Vec<TokenLogprob>,
    ) {
        let words = self.read_entries(delta, message);
        if !words.is_empty() {
            let words: Vec<&str> = words.iter().map(String::as_str).collect();
            reasoning::take_copies(delta, &words);
        }
        // An empty text only opens the thought.
        let silent = |key: &&str| delta.peek(key).is_some_and(|text| text == "");
        let repeats = self.thought.is_some() && WORDS.iter().any(silent);
        let words = match repeats && !WORDS.iter().any(|key| seen(delta, key).is_some()) {
            true => None,
            false => reasoning::read_words(delta),
        };
        let state = STATES
            .into_iter()
            .find_map(|key| delta.take(key, sealed(ORIGIN)));
        if words.is_none() && state.is_none() {
            return;
        }
        let node = match self.thought {
            Some(node) => node,
            None => {
                let thought = Kind::Reasoning(Reasoning::default());
                let node = Node::new(Role::Assistant, thought);
                let node = self.open(Member::Thought, message, node);
                if self.entries.is_empty() {
                    self.chain = Chain::after_words();
                }
                self.thought = Some(node);
                node
            }
        };
        if let Some(text) = words {
            let words = Delta::Reasoning {
                surface: ReasoningSurface::Text,
                part: 0,
                text,
                logprobs,
            };
            self.assembly.delta(node, words);
        }
        if let Some(sealed) = state {
            self.chain.sign();
            let state = Delta::Sealed {
                sealed,
                complete: false,
            };
            self.assembly.delta(node, state);
        }
    }

    /// Returns the words of the entries, which another member may repeat.
    fn read_entries(&mut self, delta: &mut Reader, message: MessageId) -> Vec<String> {
        let mut words = Vec::new();
        let _ = delta.list(DETAILS, |value| {
            let text = |key: &str| {
                let text = value.get(key).and_then(Value::as_str);
                text.filter(|text| !text.is_empty()).map(str::to_owned)
            };
            let mut entry = Entry {
                node: 0,
                kind: text("type"),
                id: text("id"),
                index: value.get("index").and_then(Value::as_u64),
            };
            let node = reasoning::read_detail(value)?;
            words.extend(reasoning::words(&node).map(str::to_owned));
            let layout = node.layout(ORIGIN).cloned().unwrap_or_default();
            match self.continued(&entry, &node) {
                Some(index) => {
                    let mut node = node;
                    if matches!(&node.kind, Kind::Reasoning(thought) if thought.sealed.is_some()) {
                        self.chain.sign();
                    }
                    if let Kind::Reasoning(thought) = &mut node.kind {
                        thought.redacted = false;
                    }
                    let deltas = take_deltas(&mut node);
                    self.extend(index, deltas);
                }
                None => {
                    let mut node = node;
                    self.chain.push(&mut node);
                    if !matches!(node.kind, Kind::Reasoning(_)) {
                        self.whole(Member::Entry, message, node);
                        return Ok(((), Slot::Object(layout)));
                    }
                    entry.node = self.open(Member::Entry, message, node);
                    self.entries.push(entry);
                }
            }
            Ok(((), Slot::Object(layout)))
        });
        words
    }

    /// The node that a piece of an entry goes on with: the one with the same names, or the latest
    /// one when neither has any.
    fn continued(&self, piece: &Entry, node: &Node) -> Option<u32> {
        let agree = |entry: &Entry| {
            entry.kind == piece.kind
                && (entry.id == piece.id || entry.id.is_none() || piece.id.is_none())
                && (entry.index == piece.index || entry.index.is_none() || piece.index.is_none())
        };
        let named = |entry: &Entry| entry.id.is_some() || entry.index.is_some();
        let last = self.entries.last();
        let found = if named(piece) {
            self.entries
                .iter()
                .rfind(|entry| named(entry) && agree(entry))
        } else {
            last.filter(|entry| !named(entry) || signs_words(node))
                .filter(|entry| agree(entry))
        }?;
        // Only an explicit shared identity makes consecutive encrypted fragments one entry.
        let holds = |node: &Node| {
            matches!(&node.kind, Kind::Reasoning(Reasoning { sealed: Some(_), text, summary, .. })
                if text.is_empty() && summary.is_empty())
        };
        let again = !named(piece) && holds(node) && holds(self.assembly.node(found.node));
        (!again && self.assembly.is_open(found.node)).then_some(found.node)
    }

    /// The latest text node.
    fn text(&self) -> Option<u32> {
        self.content
            .filter(|node| matches!(self.assembly.node(*node).kind, Kind::Text(_)))
    }

    /// Returns the scores that no text took.
    fn read_content(
        &mut self,
        delta: &mut Reader,
        message: MessageId,
        mut scores: Vec<TokenLogprob>,
    ) -> Vec<TokenLogprob> {
        let refuses = seen(delta, "refusal").is_some();
        if let Some(text) = delta.take("content", filled) {
            let node = match self.text().filter(|node| self.assembly.is_open(*node)) {
                Some(node) => node,
                None => {
                    let node = Node::text(Role::Assistant, String::new());
                    let node = self.open(Member::Content, message, node);
                    self.content = Some(node);
                    node
                }
            };
            let words = Delta::Text {
                text,
                logprobs: std::mem::take(&mut scores),
                citations: Vec::new(),
            };
            self.assembly.delta(node, words);
        } else if delta.peek("content").is_some_and(Value::is_array) {
            let _ = delta.list("content", |value| Ok(((), self.read_part(value, message))));
        }
        if let Some(node) = self.text() {
            // Their ranges can reach into text that is still to come.
            let citations = citations::list(delta, u64::MAX);
            let scores = match refuses {
                true => Vec::new(),
                false => std::mem::take(&mut scores),
            };
            if !citations.is_empty() || !scores.is_empty() {
                self.assembly.amend(node, citations, scores);
            }
        }
        scores
    }

    fn read_part(&mut self, value: Value, message: MessageId) -> Slot {
        let mut node = content::part(value, &Role::Assistant);
        let layout = node.layout(ORIGIN).cloned();
        let slot = layout.map_or(Slot::Typed(Spelling::Plain), Slot::Object);
        let streams = matches!(node.kind, Kind::Text(_) | Kind::Reasoning(_));
        let same = self.content.filter(|open| {
            let kind = &self.assembly.node(*open).kind;
            self.assembly.is_open(*open)
                && std::mem::discriminant(kind) == std::mem::discriminant(&node.kind)
        });
        match same.filter(|_| streams) {
            Some(open) => {
                let deltas = take_deltas(&mut node);
                self.extend(open, deltas);
            }
            None => {
                let index = self.open(Member::Content, message, node);
                if !streams {
                    self.assembly.close(index, None);
                }
                self.content = Some(index);
            }
        }
        // A finished part holds its layout itself.
        if streams {
            slot
        } else {
            Slot::Typed(Spelling::Plain)
        }
    }

    fn read_refusal(
        &mut self,
        delta: &mut Reader,
        message: MessageId,
        logprobs: Vec<TokenLogprob>,
    ) {
        let Some(text) = delta.take("refusal", filled) else {
            return;
        };
        let node = match self.refusal {
            Some(node) => node,
            None => self.open(Member::Refusal, message, message::refusal(String::new())),
        };
        self.refusal = Some(node);
        let words = Delta::Text {
            text,
            logprobs,
            citations: Vec::new(),
        };
        self.assembly.delta(node, words);
    }

    fn read_audio(&mut self, delta: &mut Reader, message: MessageId) {
        delta.object("audio", |audio| {
            let known = self.audio.map(|node| self.assembly.node(node));
            let id = match known.is_some_and(|node| node.id.is_some()) {
                true => None,
                false => audio.take("id", filled),
            };
            let node = match self.audio {
                Some(node) => node,
                None => {
                    let source = Source::Inline {
                        data: String::new(),
                    };
                    let mut node = message::speech(source, Generated::default());
                    node.id = id.clone();
                    self.open(Member::Audio, message, node)
                }
            };
            let first = self.audio.replace(node).is_none();
            if let Some(data) = audio.take_spelled("data", base64) {
                self.assembly.delta(node, Delta::Recording { data });
            }
            if let Some(text) = audio.take("transcript", string) {
                self.assembly.delta(node, Delta::Transcript { text });
            }
            let known = match &self.assembly.node(node).kind {
                Kind::Media(media) => media.generated.as_ref().and_then(|media| media.expires_at),
                _ => None,
            };
            let expires_at = match known {
                Some(_) => None,
                None => audio.take("expires_at", signed),
            };
            let late = id.filter(|_| !first);
            if late.is_some() || expires_at.is_some() {
                let generated = Box::new(Generated {
                    expires_at,
                    ..Generated::default()
                });
                self.assembly.delta(
                    node,
                    Delta::Generated {
                        id: late,
                        generated,
                    },
                );
            }
        });
    }

    fn complete(&mut self) {
        if self.calls.is_broken() {
            self.assembly.error(ApiError {
                code: Some("upstream_malformed_call".to_owned()),
                message: Some("the upstream sent a tool call without a name".to_owned()),
                ..ApiError::default()
            });
            return;
        }
        for (_, index) in &self.nodes {
            let node = self.assembly.node(*index);
            if let Kind::Text(text) = &node.kind
                && !text.citations.is_empty()
            {
                let mut node = node.clone();
                if let Kind::Text(text) = &mut node.kind {
                    let length = text.text.chars().count() as u64;
                    citations::fit(&mut text.citations, length);
                }
                self.assembly.close(*index, Some(node));
            }
        }
        self.nodes.sort_by_key(|(member, _)| *member);
        let order = self.nodes.iter().map(|(_, node)| *node);
        let output = self.assembly.streamed(order);
        let calls = self
            .nodes
            .iter()
            .any(|(member, _)| *member == Member::Calls);
        let finish = self.finish.take();
        let mut end = ending(finish.map(|name| finish_of(&name, calls)));
        end.usage = self.usage.take().map(|mut usage| {
            usage.service.tier = usage.service.tier.take().or(self.tier.take());
            usage
        });
        self.assembly.done(output, end);
    }
}

/// Whether a piece without a name only brings the signature of the words before it.
fn signs_words(node: &Node) -> bool {
    matches!(&node.kind, Kind::Reasoning(thought) if thought.sealed.is_some() && !thought.redacted)
}

impl DecodeStream for StreamDecoder {
    fn push(&mut self, name: Option<&str>, data: Value) -> Vec<StreamEvent> {
        if self.assembly.has_ended() {
            return Vec::new();
        }
        let layout = match data {
            Value::Object(object) => {
                let mut frame = Reader::new(object);
                self.read_frame(&mut frame);
                frame.finish()
            }
            _ => Layout::default(),
        };
        self.assembly.take(ORIGIN, name, Some(layout))
    }

    fn finish(&mut self) -> Vec<StreamEvent> {
        if self.assembly.has_ended() {
            return Vec::new();
        }
        if self.finish.is_none() {
            return self.assembly.disconnected();
        }
        self.complete();
        self.assembly.take(ORIGIN, None, None)
    }
}
