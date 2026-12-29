//! Writes a stream.
//!
//! The events of a frame of this protocol go back into that frame. The events of any other frame
//! become one chunk with a delta. The finish reason and the usage follow at the end, each in a
//! chunk of its own.

use super::response::{
    choice_layout, completion_id, created, finish_name, is_ending, write_scores, write_usage,
};
use super::stream_chunk::Chunk;
use super::stream_nodes::Nodes;
use super::write::Scores;
use super::{Form, ORIGIN, errors};
use crate::urp::{
    ApiError, ChatDialect, Delta, End, EventKind, Fallback, Head, Layout, Native, Slot,
    StreamEvent, StreamedNode, Usage,
    codec::value::{Object, Put},
    codec::{Client, EncodeStream, ReasoningCopy, WireFrame},
};
use serde_json::{Map, Value, json};

pub struct StreamEncoder {
    reader: Reader,
    /// The models that may answer in its place, see [`Fallback`].
    fallbacks: Vec<String>,
    wants_usage: bool,
    id: String,
    created: i64,
    extra: Object,
    nodes: Nodes,
    usage: Option<Usage>,
    sent_finish: bool,
    sent_usage: bool,
    ended: bool,
}

/// What the [`Form`] of the client says, for as long as the stream lasts.
struct Reader {
    model: String,
    envelopes: bool,
    words: Option<&'static str>,
    details: bool,
    copy: ReasoningCopy,
    hides: bool,
}

impl Reader {
    fn form(&self) -> Form<'_> {
        Form {
            dialect: ChatDialect::Generic,
            capabilities: None,
            issuer: self.envelopes.then_some(&self.model),
            words: self.words,
            details: self.details,
            copy: self.copy,
            hides: self.hides,
        }
    }
}

impl StreamEncoder {
    pub fn new(client: &Client<'_>) -> Self {
        let form = Form::client(client);
        Self {
            reader: Reader {
                model: client.model.to_owned(),
                envelopes: client.envelopes,
                words: form.words,
                details: form.details,
                copy: form.copy,
                hides: form.hides,
            },
            fallbacks: match &client.request.fallback {
                Some(Fallback::Models(models)) => {
                    models.iter().map(|entry| entry.model.clone()).collect()
                }
                _ => Vec::new(),
            },
            wants_usage: client.request.stream_usage == Some(true),
            id: String::new(),
            created: 0,
            extra: Map::new(),
            nodes: Nodes::default(),
            usage: None,
            sent_finish: false,
            sent_usage: false,
            ended: false,
        }
    }

    fn start(&mut self, head: Head) {
        let Head {
            id,
            model,
            requested_model: _,
            created_at,
            extra,
            native: _,
        } = head;
        if self.fallbacks.contains(&model) {
            self.reader.model = model;
        }
        self.id = completion_id(id);
        self.created = created(created_at);
        self.extra = extra;
    }

    /// Opens the frame that the events came in. The upstream only says that a count is still
    /// missing because the gateway asked for it.
    fn open_frame(&mut self, mut native: Native) -> Option<Layout> {
        let missing = |layout: &Layout| layout.get("usage") == Some(&Slot::Raw(Value::Null));
        if !self.wants_usage && native.layout(ORIGIN).is_some_and(missing) {
            native.remove_unknown("usage");
        }
        let layout = native.into_layout(ORIGIN)?;
        self.sent_finish |= is_ending(&layout);
        // The counts follow the finish reason, which waits for words that a rule holds back.
        let only_counts = choice_layout(&layout).is_none() && layout.is_typed("usage");
        if only_counts && !self.sent_finish && !layout.is_typed("error") {
            return None;
        }
        self.nodes.enter(Some(&layout));
        Some(layout)
    }

    fn read(&mut self, kind: EventKind, framed: bool, chunk: &mut Chunk) -> Option<Box<End>> {
        let form = self.reader.form();
        match kind {
            EventKind::Start { head } => {
                self.start(*head);
                chunk.role = !framed;
            }
            EventKind::Progress { head } => self.start(*head),
            EventKind::NodeStart { index, node } => self.nodes.start(index, *node, &form, chunk),
            EventKind::NodeDelta { index, delta } => self.nodes.delta(index, delta, &form, chunk),
            EventKind::NodeDone { index, node } => self.nodes.done(index, *node, &form, chunk),
            EventKind::NodeAmend {
                index,
                citations,
                logprobs,
            } => {
                self.nodes.cite(index, citations, chunk);
                chunk.scores.content.extend(logprobs);
            }
            EventKind::Usage { usage } => {
                if framed {
                    chunk.usage = Some((*usage).clone());
                    self.sent_usage = true;
                }
                self.usage = Some(*usage);
            }
            EventKind::Done {
                messages: _,
                output,
                end,
            } => {
                for StreamedNode { index, node } in output {
                    if index.is_none() {
                        self.nodes.whole(node, &form, chunk);
                    }
                }
                return Some(end);
            }
            EventKind::Error { error } => chunk.error = Some(*error),
            // The protocol has no frame for them. A frame that only repeats something is written
            // from its layout.
            EventKind::MessageStart { .. }
            | EventKind::MessageDone { .. }
            | EventKind::Echo { .. }
            | EventKind::Opaque { .. } => {}
        }
        None
    }

    /// The object around a delta. Every chunk of a stream names the same completion.
    fn envelope(&self) -> Object {
        let mut frame = Map::new();
        frame.put("id", self.id.as_str());
        frame.put("object", "chat.completion.chunk");
        frame.put("created", self.created);
        frame.put("model", self.reader.model.as_str());
        frame
    }

    fn chunk(&self, delta: Object, scores: Scores, finish: Option<&str>) -> Value {
        let mut choice = Map::new();
        choice.put("index", 0);
        choice.put("delta", delta);
        choice.put("logprobs", Value::Null);
        write_scores(scores, false, &mut choice);
        choice.put("finish_reason", finish);
        let mut frame = self.envelope();
        frame.put("choices", vec![Value::Object(choice)]);
        Value::Object(frame)
    }

    /// Once the stream has started, the error stands in a chunk, for clients that look at the finish
    /// reason only.
    fn write_error(&self, error: ApiError) -> Value {
        let mut frame = match self.id.is_empty() {
            true => Map::new(),
            false => {
                let mut choice = Map::new();
                choice.put("index", 0);
                choice.put("delta", json!({"content": ""}));
                choice.put("finish_reason", errors::FINISH);
                let mut frame = self.envelope();
                frame.put("choices", vec![Value::Object(choice)]);
                frame
            }
        };
        frame.put("error", errors::write(error));
        Value::Object(frame)
    }

    fn write(&mut self, mut chunk: Chunk, layout: Option<Layout>) -> Vec<Value> {
        let form = self.reader.form();
        if let Some(layout) = layout {
            let frame = chunk.fill(layout, &form, self.wants_usage, self.envelope());
            return frame.into_iter().collect();
        }
        let error = chunk.error.take();
        let scores = std::mem::take(&mut chunk.scores);
        let delta = chunk.write(&Layout::default(), &form);
        let mut frames = Vec::new();
        if !delta.is_empty() || !scores.is_empty() {
            frames.push(self.chunk(delta, scores, None));
        }
        frames.extend(error.map(|error| self.write_error(error)));
        frames
    }

    fn finish(&mut self, end: End) -> Vec<Value> {
        let End {
            // The finish reason or the error says it.
            status: _,
            finish,
            stop_sequence: _,
            error,
            usage,
            // The protocol cannot take words back.
            retracted: _,
            continuation: _,
        } = end;
        if let Some(error) = error {
            return vec![self.write_error(error)];
        }
        let mut frames = Vec::new();
        if !self.sent_finish {
            let name = finish_name(
                finish.as_ref(),
                self.nodes.has_calls(),
                self.nodes.has_function_call(),
            );
            frames.push(self.chunk(Map::new(), Scores::default(), Some(name)));
        }
        let usage = usage.or(self.usage.take());
        if let Some(usage) = usage.filter(|_| self.wants_usage && !self.sent_usage) {
            let mut frame = self.envelope();
            frame.put("choices", Vec::<Value>::new());
            write_usage(usage, &Layout::default(), &mut frame);
            frames.push(Value::Object(frame));
        }
        frames
    }
}

impl EncodeStream for StreamEncoder {
    fn push(&mut self, events: Vec<StreamEvent>) -> Vec<WireFrame> {
        let mut frames = Vec::new();
        let mut layout = None;
        let mut chunk = Chunk::default();
        let mut end = None;
        self.nodes.enter(None);
        for event in events {
            if self.ended {
                break;
            }
            if let Some(native) = event.frame.and_then(|frame| frame.native) {
                layout = self.open_frame(native);
            }
            // A recording is Base64 that is complete in itself, so two pieces cannot share a chunk.
            let records = matches!(
                &event.kind,
                EventKind::NodeDelta {
                    delta: Delta::Recording { .. },
                    ..
                }
            );
            // The first chunk only says who speaks.
            if (records && chunk.audio.contains_key("data")) || chunk.role {
                frames.extend(self.write(std::mem::take(&mut chunk), layout.take()));
            }
            self.ended = matches!(event.kind, EventKind::Done { .. } | EventKind::Error { .. });
            end = self.read(event.kind, layout.is_some(), &mut chunk);
        }
        if layout.as_ref().is_some_and(is_ending) {
            let mut states = Chunk::default();
            self.nodes.seal_all(&self.reader.form(), &mut states);
            frames.extend(self.write(states, None));
        }
        frames.extend(self.write(chunk, layout));
        if let Some(end) = end {
            frames.extend(self.finish(*end));
        }
        let wire = |mut data: Value| {
            if let Value::Object(frame) = &mut data {
                frame.extend(self.extra.clone());
            }
            WireFrame { name: None, data }
        };
        frames.into_iter().map(wire).collect()
    }
}
