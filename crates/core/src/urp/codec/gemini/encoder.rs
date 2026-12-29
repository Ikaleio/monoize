//! Writes a stream. The frames of one batch become one frame.
//!
//! A client can only append parts, so everything goes out once and in order. Text and thoughts go
//! out as they come. Any other node waits for its end, because the protocol has no increments for
//! it, except for those that this protocol itself sent.

use super::annotations::{self, Cited};
use super::names::{ProtoNames, fill};
use super::parts::is_raw_audio;
use super::response::{
    candidate_layout, error_body, failure, is_ending, name, write_end, write_head,
};
use super::write::{self, Receiver, words};
use super::{ORIGIN, usage};
use crate::urp::{
    ApiError, Citation, Delta, End, EventKind, Head, Kind, Layout, Losses, Node, ReasoningSurface,
    Slot, StreamEvent, Text, TokenLogprob, Unsupported, Usage,
    codec::media::write_base64,
    codec::stream::apply_delta,
    codec::value::{Object, Put},
    codec::{Client, EncodeStream, WireFrame},
};
use serde_json::{Map, Value};
use std::collections::HashMap;

/// A node on its way out.
#[derive(Debug)]
struct Sent {
    /// What is known. The words of a text stay here, because offsets into them can follow.
    node: Node,
    /// Whether a part of it is on the wire.
    started: bool,
    /// How many citations and scores are on the wire.
    citations: usize,
    logprobs: usize,
    /// Position among the parts of the message, and bytes of answer text in front.
    part: usize,
    before: usize,
    /// The surface and the part of a thought that the client sees.
    shown: Option<(ReasoningSurface, u32)>,
}

impl Sent {
    /// A complete part of this protocol goes out as it came.
    fn is_whole(&self) -> bool {
        self.node.layout(ORIGIN).is_some()
    }

    fn text(&self) -> &str {
        match &self.node.kind {
            Kind::Text(text) => &text.text,
            Kind::Refusal(refusal) => &refusal.text,
            _ => "",
        }
    }

    /// Gives the node its place in the message, unless it has one.
    fn place(&mut self, parts: &mut usize, bytes: usize) {
        if !std::mem::replace(&mut self.started, true) {
            self.part = *parts;
            self.before = bytes;
            *parts += 1;
        }
    }

    /// Passes on the citations and scores that no delta brought.
    fn note(&mut self, index: u32, batch: &mut Batch) {
        if let Kind::Text(text) = &self.node.kind {
            let citations = text.citations.get(self.citations..).unwrap_or_default();
            let logprobs = text.logprobs.get(self.logprobs..).unwrap_or_default();
            batch.note(index, citations.to_vec(), logprobs.to_vec());
        }
    }
}

/// The frame under construction.
#[derive(Debug, Default)]
struct Batch {
    /// How the frame arrived, when it is one of this protocol.
    layout: Option<Layout>,
    parts: Vec<Value>,
    /// The node of the last part, as long as more of the node may go into that part.
    last: Option<u32>,
    /// The last part only says that a thought started.
    blank: bool,
    citations: Vec<(u32, Citation)>,
    searches: super::search::Searches,
    logprobs: Vec<TokenLogprob>,
    usage: Option<Usage>,
    end: Option<End>,
}

impl Batch {
    fn candidate(&self) -> Option<&Layout> {
        candidate_layout(self.layout.as_ref()?)
    }

    /// How the next part arrived, unless its node knows that.
    fn slot(&self) -> Option<&Layout> {
        let content = self.candidate()?.nested("content")?;
        match content.get("parts")? {
            Slot::List(slots) => match slots.get(self.parts.len())? {
                Slot::Object(part) => Some(part),
                _ => None,
            },
            _ => None,
        }
    }

    fn open(&mut self, node: u32, part: Object) {
        self.parts.push(Value::Object(part));
        self.last = Some(node);
        self.blank = false;
    }

    /// The last part, when it belongs to the node.
    fn part_of(&mut self, node: u32) -> Option<&mut Object> {
        let last = self.last == Some(node);
        match self.parts.last_mut().filter(|_| last) {
            Some(Value::Object(part)) => Some(part),
            _ => None,
        }
    }

    /// Adds words of a node. A frame of this protocol keeps its parts apart.
    fn say(&mut self, node: u32, text: &str, thought: bool) {
        let joins = self.blank || self.layout.is_none();
        if joins
            && let Some(Value::String(words)) = self.part_of(node).and_then(|p| p.get_mut("text"))
        {
            words.push_str(text);
            self.blank = false;
        } else {
            self.open(node, words(text.to_owned(), thought));
        }
    }

    /// Ends a thought that showed nothing. Clients drop thoughts from their history, so its state
    /// goes into a part that is none.
    fn discard_blank(&mut self, node: u32) {
        if self.blank && self.last == Some(node) {
            self.parts.pop();
        }
        self.last = None;
        self.blank = false;
    }

    fn note(&mut self, node: u32, citations: Vec<Citation>, mut logprobs: Vec<TokenLogprob>) {
        let citations = citations.into_iter().map(|citation| (node, citation));
        self.citations.extend(citations);
        self.logprobs.append(&mut logprobs);
    }

    fn sign(&mut self, node: u32, signature: String, thought: bool) {
        if self.part_of(node).is_none() {
            self.open(node, words(String::new(), thought));
        }
        if let Some(part) = self.part_of(node) {
            part.put("thoughtSignature", signature);
        }
    }
}

#[derive(Debug)]
pub struct StreamEncoder {
    model: String,
    envelopes: bool,
    head: Head,
    nodes: HashMap<u32, Sent>,
    /// How many parts and how many bytes of answer text the client has.
    parts: usize,
    bytes: usize,
    /// The sources that the client has.
    chunks: Vec<Value>,
    /// A later citation can supply the title of a translated source. Text goes out immediately.
    untitled: Vec<(Option<usize>, Value)>,
    /// Totals that wait for the last frame.
    usage: Option<Usage>,
    /// The client knows how the answer ended.
    finished: bool,
}

impl StreamEncoder {
    pub fn new(client: &Client<'_>) -> Self {
        Self {
            model: client.model.to_owned(),
            envelopes: client.envelopes,
            head: Head::default(),
            nodes: HashMap::new(),
            parts: 0,
            bytes: 0,
            chunks: Vec::new(),
            untitled: Vec::new(),
            usage: None,
            finished: false,
        }
    }

    fn start(&mut self, index: u32, node: Node, batch: &mut Batch) {
        let mut sent = Sent {
            node,
            started: false,
            citations: 0,
            logprobs: 0,
            part: 0,
            before: 0,
            shown: None,
        };
        if !sent.is_whole() {
            match &sent.node.kind {
                Kind::Reasoning(_) => {
                    sent.place(&mut self.parts, self.bytes);
                    batch.open(index, words(String::new(), true));
                    batch.blank = true;
                }
                Kind::ToolCall(call) if is_call_fragment(batch) => {
                    let mut start = Map::new();
                    start.put("name", call.name.as_str());
                    start.put_some("id", call.call_id.as_deref());
                    sent.place(&mut self.parts, self.bytes);
                    batch.open(index, call_part(start));
                }
                _ => {}
            }
        }
        self.nodes.insert(index, sent);
    }

    fn delta(&mut self, index: u32, delta: Delta, batch: &mut Batch) {
        let Some(sent) = self.nodes.get_mut(&index) else {
            return;
        };
        if sent.is_whole() {
            apply_delta(&mut sent.node, &delta);
            return;
        }
        match &delta {
            Delta::Text {
                text,
                logprobs,
                citations,
            } => {
                let facts = !logprobs.is_empty() || !citations.is_empty();
                if !text.is_empty() || (batch.layout.is_some() && !facts) {
                    sent.place(&mut self.parts, self.bytes);
                    self.bytes += text.len();
                    batch.say(index, text, false);
                }
                sent.citations += citations.len();
                sent.logprobs += logprobs.len();
                batch.note(index, citations.clone(), logprobs.clone());
                apply_delta(&mut sent.node, &delta);
            }
            Delta::Reasoning {
                surface,
                part,
                text,
                logprobs: _,
            } => {
                if text.is_empty() && batch.layout.is_none() {
                    return;
                }
                let (shown, last) = *sent.shown.get_or_insert((*surface, *part));
                if shown != *surface {
                    return;
                }
                if last != *part {
                    sent.shown = Some((shown, *part));
                    batch.say(index, "\n\n", true);
                }
                batch.say(index, text, true);
            }
            Delta::Arguments { .. } if sent.started => {
                if batch.part_of(index).is_none() {
                    batch.open(index, call_part(Map::new()));
                }
            }
            Delta::Signature { signature } if sent.started && is_call(&sent.node) => {
                let receiver = Receiver::Client {
                    issuer: self.envelopes.then_some(&self.model),
                };
                let signature = receiver.seal(signature.clone(), &mut Losses::default());
                if let (Some(signature), Some(part)) = (signature, batch.part_of(index)) {
                    part.put("thoughtSignature", signature);
                }
            }
            Delta::Recording { data } if is_recording(&sent.node) => {
                sent.place(&mut self.parts, self.bytes);
                let part = recording(&sent.node, data.clone(), batch.slot());
                batch.open(index, part);
            }
            delta => apply_delta(&mut sent.node, delta),
        }
    }

    /// Writes what the client does not have of a complete node.
    fn end(&mut self, index: u32, mut node: Node, batch: &mut Batch) -> Result<(), Unsupported> {
        let receiver = Receiver::Client {
            issuer: self.envelopes.then_some(&self.model),
        };
        let losses = &mut Losses::default();
        let Some(sent) = self.nodes.get_mut(&index) else {
            return Ok(());
        };
        if batch.searches.take(&mut node.kind) {
            let missing = |(index, chunk): &mut (Option<usize>, Value)| {
                index.is_none() && chunk.pointer("/web/title").is_none()
            };
            self.untitled
                .extend(batch.searches.chunks.extract_if(.., missing));
            return Ok(());
        }
        let native = node.layout(ORIGIN).is_some();
        let signature = node.signature.take_if(|_| !native);
        match &mut node.kind {
            Kind::Text(_) | Kind::Refusal(_) if !native => {
                let known = sent.text().len();
                sent.node = node;
                let rest = sent.text().get(known..).unwrap_or_default().to_owned();
                if !rest.is_empty() {
                    sent.place(&mut self.parts, self.bytes);
                    self.bytes += rest.len();
                    batch.say(index, &rest, false);
                }
                sent.note(index, batch);
                if let Some(signature) = signature.and_then(|sealed| receiver.seal(sealed, losses))
                {
                    sent.place(&mut self.parts, self.bytes);
                    batch.sign(index, signature, false);
                }
                return Ok(());
            }
            Kind::Reasoning(thought) if !native => {
                let mut shown = sent.shown.is_some();
                let text = std::mem::take(&mut thought.text);
                let text = write::shown(text, std::mem::take(&mut thought.summary));
                if let Some(text) = text.filter(|text| !shown && !text.is_empty()) {
                    batch.say(index, &text, true);
                    shown = true;
                }
                let sealed = thought.sealed.take();
                if let Some(signature) = sealed.and_then(|sealed| receiver.seal(sealed, losses)) {
                    if !shown {
                        batch.discard_blank(index);
                    }
                    batch.sign(index, signature, shown);
                }
                return Ok(());
            }
            // Its increments are out.
            Kind::ToolCall(_) | Kind::Media(_) if sent.started => return Ok(()),
            _ => {}
        }
        node.signature = node.signature.take().or(signature);
        sent.node.kind = match &mut node.kind {
            Kind::Text(text) => Kind::Text(Text {
                text: text.text.clone(),
                citations: std::mem::take(&mut text.citations),
                logprobs: std::mem::take(&mut text.logprobs),
            }),
            _ => Kind::Empty,
        };
        if let Some(Value::Object(part)) = write::part(node, receiver, losses)? {
            sent.place(&mut self.parts, self.bytes);
            self.bytes += sent.text().len();
            batch.open(index, part);
            sent.note(index, batch);
        }
        Ok(())
    }

    fn event(&mut self, event: EventKind, batch: &mut Batch) -> Result<(), Box<ApiError>> {
        match event {
            EventKind::Start { head } | EventKind::Progress { head } => {
                let known = std::mem::replace(&mut self.head, *head).id;
                if self.head.id.is_empty() {
                    self.head.id = known;
                }
                name(&mut self.head);
            }
            EventKind::NodeStart { index, node } => self.start(index, *node, batch),
            EventKind::NodeDelta { index, delta } => self.delta(index, delta, batch),
            EventKind::NodeDone { index, node } => {
                self.end(index, *node, batch).map_err(refused)?;
            }
            EventKind::NodeAmend {
                index,
                citations,
                logprobs,
            } => batch.note(index, citations, logprobs),
            EventKind::Usage { usage } => batch.usage = Some(*usage),
            EventKind::Done { output, end, .. } => {
                let mut end = *end;
                if let Some(error) = failure(&mut end) {
                    return Err(Box::new(error));
                }
                let unseen = output.into_iter().filter(|entry| entry.index.is_none());
                let next = self.nodes.keys().max().map_or(0, |last| last + 1);
                for (index, entry) in (next..).zip(unseen) {
                    self.start(index, entry.node.clone(), batch);
                    self.end(index, entry.node, batch).map_err(refused)?;
                }
                batch.searches.chunks.append(&mut self.untitled);
                batch.end = Some(end);
            }
            EventKind::Error { error } => return Err(error),
            // A message has no place of its own, and an echo has nothing but its layout.
            EventKind::MessageStart { .. }
            | EventKind::MessageDone { .. }
            | EventKind::Echo { .. }
            | EventKind::Opaque { .. } => {}
        }
        Ok(())
    }

    /// `None` when the client would learn nothing from the frame.
    fn frame(&mut self, batch: Batch) -> Option<Value> {
        let Batch {
            layout,
            parts,
            last: _,
            blank: _,
            citations,
            searches,
            logprobs,
            mut usage,
            end,
        } = batch;
        if layout.is_none() {
            self.usage = usage.take().or(self.usage.take());
            let silent = parts.is_empty()
                && citations.is_empty()
                && logprobs.is_empty()
                && searches.is_empty();
            if silent && (end.is_none() || self.finished) {
                return None;
            }
        }
        let mut object = write_head(&self.head, &self.model, layout.as_ref());
        let own = layout.as_ref().and_then(candidate_layout);
        let mut candidate = Map::new();
        let content = own.and_then(|own| own.nested("content"));
        if content.is_some() || !parts.is_empty() {
            let mut typed = Map::new();
            if content.is_none_or(|content| content.is_typed("role")) {
                typed.put("role", "model");
            }
            if !parts.is_empty() {
                typed.put("parts", parts);
            }
            candidate.put("content", typed);
        }
        let cited = citations.into_iter().filter_map(|(node, citation)| {
            let sent = self.nodes.get(&node)?;
            Some(Cited {
                citation,
                node,
                text: sent.text(),
                part: layout.is_none().then_some(sent.part),
                before: sent.before,
            })
        });
        annotations::write_citations(
            cited.collect(),
            searches,
            own,
            &mut self.chunks,
            &mut candidate,
            &mut Losses::default(),
        );
        annotations::write_logprobs(&logprobs, own, &mut candidate);
        let usage = match end {
            Some(mut end) if !self.finished => {
                let total = end.usage.take().or(self.usage.take());
                write_end(end, None, &mut candidate);
                self.finished = true;
                total
            }
            _ => usage,
        };
        object.put_some("usageMetadata", usage.map(usage::write));
        if own.is_none() && !candidate.is_empty() {
            candidate.put("index", 0);
        }
        if own.is_some() || !candidate.is_empty() {
            object.put("candidates", vec![candidate]);
        }
        self.finished |= layout.as_ref().is_some_and(is_ending);
        let mut frame = fill(layout.unwrap_or_default(), object);
        frame.extend(self.head.extra.clone());
        Some(Value::Object(frame))
    }
}

impl EncodeStream for StreamEncoder {
    fn push(&mut self, events: Vec<StreamEvent>) -> Vec<WireFrame> {
        let mut batch = Batch::default();
        let mut frames = Vec::new();
        for event in events {
            if let Some(native) = event.frame.and_then(|frame| frame.native) {
                batch.layout = native.into_layout(ORIGIN);
            }
            match event.kind {
                EventKind::Opaque { origin, data, .. } if origin == ORIGIN => frames.push(data),
                kind => {
                    if let Err(error) = self.event(kind, &mut batch) {
                        self.finished = true;
                        frames.push(error_body(*error, batch.layout.take()));
                        return frames.into_iter().map(wire).collect();
                    }
                }
            }
        }
        frames.extend(self.frame(batch));
        frames.into_iter().map(wire).collect()
    }
}

fn wire(data: Value) -> WireFrame {
    WireFrame { name: None, data }
}

/// The answer has started, so only an error can tell the client that it cannot get the rest.
fn refused(error: Unsupported) -> Box<ApiError> {
    Box::new(ApiError {
        message: Some(error.to_string()),
        ..ApiError::default()
    })
}

fn is_call(node: &Node) -> bool {
    matches!(node.kind, Kind::ToolCall(_))
}

fn is_recording(node: &Node) -> bool {
    matches!(&node.kind, Kind::Media(media) if is_raw_audio(media))
}

/// Whether the next part of the frame is a piece of a call.
fn is_call_fragment(batch: &Batch) -> bool {
    let part = batch.slot();
    part.is_some_and(|part| part.nested(&part.name("functionCall")).is_some())
}

fn call_part(call: Object) -> Object {
    let mut part = Map::new();
    part.put("functionCall", call);
    part
}

/// The next piece of a recording. `layout` is how the part arrived.
fn recording(node: &Node, data: String, layout: Option<&Layout>) -> Object {
    let blob = layout.and_then(|part| part.nested(&part.name("inlineData")));
    let spelling = blob.and_then(|blob| blob.spelling("data"));
    let mut blob = Map::new();
    if let Kind::Media(media) = &node.kind {
        blob.put_some("mimeType", media.media_type.as_deref());
    }
    blob.put("data", write_base64(data, spelling));
    let mut part = Map::new();
    part.put("inlineData", blob);
    part
}
