//! Reads a stream. Each frame is a response object that holds the next parts of the answer.
//!
//! The protocol has no terminal frame. Counts, sources and other candidates can follow a finish
//! reason, and older models send one with every frame. The reason therefore stays in the layout of
//! its frame, and the end comes when the connection closes.

use super::annotations::{self, Answer, Place};
use super::names::ProtoNames;
use super::partial_args::PartialArgs;
use super::parts::{self, is_raw_audio};
use super::request::role;
use super::response::{blocked, blocked_end, is_first, read_end, read_error, read_head};
use super::{ORIGIN, usage};
use crate::urp::{
    ApiError, Delta, End, EventKind, FinishReason, Head, Kind, Message, MessageId, Node, Reader,
    Role, Slot, Source, Spelling, StreamEvent, ToolCall, ToolSyntax, Usage,
    codec::DecodeStream,
    codec::stream::{Assembly, take_deltas},
    codec::value::{filled, is_filled, sealed, token},
};
use serde_json::Value;
use std::collections::BTreeMap;

fn either<'a>(object: &'a Value, camel: &str, snake: &str) -> Option<&'a Value> {
    object.get(camel).or_else(|| object.get(snake))
}

/// Whether another piece of a call, or of one of its values, follows.
fn continues(object: &Value) -> bool {
    either(object, "willContinue", "will_continue") == Some(&Value::Bool(true))
}

/// A part that only adds to the one before it.
#[derive(Debug, PartialEq, Eq)]
enum Fragment {
    Text,
    Thought,
    /// Of this media type.
    Audio(Option<String>),
}

fn fragment(node: &Node) -> Option<Fragment> {
    let layout = node.layout(ORIGIN)?;
    let unknown = node.native.as_ref()?.unknown();
    let transcription = layout.has(&layout.name("audioTranscription"));
    if !unknown.is_empty() || transcription || node.signature.is_some() {
        return None;
    }
    match &node.kind {
        Kind::Text(_) => Some(Fragment::Text),
        Kind::Reasoning(thought) if thought.sealed.is_none() => Some(Fragment::Thought),
        Kind::Media(media) if is_raw_audio(media) => {
            Some(Fragment::Audio(media.media_type.clone()))
        }
        _ => None,
    }
}

#[derive(Debug, Default)]
pub struct StreamDecoder {
    assembly: Assembly,
    head: Head,
    message: Option<MessageId>,
    /// How many nodes the answer has.
    nodes: u32,
    /// The node that the next fragment of the same kind extends.
    open: Option<(u32, Fragment)>,
    /// The call whose arguments are still coming.
    call: Option<(u32, PartialArgs)>,
    /// The arguments of a call were not readable.
    broken: bool,
    has_calls: bool,
    searched: bool,
    /// Every source that the provider listed.
    chunks: Vec<Value>,
    usage: Option<Usage>,
    end: Option<End>,
}

impl StreamDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    fn candidate(&mut self, candidate: &mut Reader) {
        let mut places = Vec::new();
        candidate.object("content", |content| self.content(content, &mut places));
        self.annotate(candidate, places);
        self.end = read_end(candidate, self.has_calls).or(self.end.take());
    }

    fn content(&mut self, content: &mut Reader, places: &mut Vec<Place>) {
        if self.message.is_none() {
            self.message = Some(self.assembly.open_message(Message::default()));
        }
        let _ = content.take_spelled("role", |value| {
            match value.as_str().map(role) == Some(Role::Assistant) {
                true => token(value),
                false => Err(value),
            }
        });
        let _ = content.take_slot("parts", |value| {
            let parts = match value {
                Value::Array(parts) if !parts.is_empty() => parts,
                Value::Object(_) => vec![value],
                other => return Err(other),
            };
            let parts = parts.into_iter().enumerate();
            let slots = parts.map(|(part, value)| self.part(part, value, places));
            Ok(((), Slot::List(slots.collect())))
        });
    }

    /// Returns how the part was written. A node of its own keeps that itself.
    fn part(&mut self, part: usize, value: Value, places: &mut Vec<Place>) -> Slot {
        let value = match self.call_fragment(value) {
            Ok(slot) => return slot,
            Err(other) => other,
        };
        let mut node = parts::part(value, &Role::Assistant);
        node.msg = self.message;
        let length = match &node.kind {
            Kind::Text(text) => Some(text.text.len()),
            Kind::ToolCall(_) => {
                self.finish_call();
                self.has_calls = true;
                None
            }
            _ => None,
        };
        let mut slot = Slot::Typed(Spelling::Plain);
        let fragment = fragment(&node);
        if fragment.is_some() {
            slot = Slot::Object(node.take_layout(ORIGIN));
        }
        // A rule that removes the state then knows from the start that nothing is left.
        let mut deltas = match node.is_lone_state() {
            true => Vec::new(),
            false => take_deltas(&mut node),
        };
        if let (Some(Fragment::Audio(_)), Kind::Media(media)) = (&fragment, &mut node.kind)
            && let Source::Inline { data } = &mut media.source
        {
            deltas.push(Delta::Recording {
                data: std::mem::take(data),
            });
        }
        let index = match &self.open {
            Some((index, open)) if Some(open) == fragment.as_ref() => *index,
            _ => self.start(node),
        };
        if let Some(length) = length {
            let base = match &self.assembly.node(index).kind {
                Kind::Text(text) => text.text.len(),
                _ => 0,
            };
            places.push(Place {
                part,
                node: index,
                base,
                length,
            });
        }
        for delta in deltas {
            self.assembly.delta(index, delta);
        }
        match fragment {
            Some(fragment) => self.open = Some((index, fragment)),
            None => self.assembly.close(index, None),
        }
        slot
    }

    /// Starts a node, which ends the one before it.
    fn start(&mut self, node: Node) -> u32 {
        self.close_open();
        let index = self.assembly.open(node);
        self.nodes = index + 1;
        index
    }

    fn close_open(&mut self) {
        if let Some((index, _)) = self.open.take() {
            self.assembly.close(index, None);
        }
    }

    /// Reads a piece of a call that comes in several parts. The first piece names the call, and
    /// the last one does not announce another. Returns any other part unchanged.
    ///
    /// The increments stay in the layout, because their JSON text cannot give them back.
    fn call_fragment(&mut self, value: Value) -> Result<Slot, Value> {
        let Some(call) = either(&value, "functionCall", "function_call") else {
            return Err(value);
        };
        let increments = either(call, "partialArgs", "partial_args").cloned();
        let named = is_filled(call.get("name"));
        let more = continues(call);
        if !more && increments.is_none() && (named || self.call.is_none()) {
            return Err(value);
        }
        let Value::Object(object) = value else {
            return Err(value);
        };
        let increments = match increments {
            Some(Value::Array(increments)) => increments,
            _ => Vec::new(),
        };
        let mut reader = Reader::new(object);
        // Also without a name: an encoder writes an empty call, and the layout fills in the rest.
        let start = reader.group(&reader.name("functionCall"), |call| {
            named.then(|| {
                Kind::ToolCall(ToolCall {
                    call_id: call.take("id", filled),
                    name: call.take("name", filled).unwrap_or_default(),
                    namespace: None,
                    syntax: ToolSyntax::Function,
                    arguments: None,
                    caller: None,
                    detached: false,
                })
            })
        });
        if let Some(kind) = start.flatten() {
            // The next call can start without a last piece of this one.
            self.finish_call();
            let mut node = Node::new(Role::Assistant, kind);
            node.msg = self.message;
            let index = self.start(node);
            self.call = Some((index, PartialArgs::new()));
            self.has_calls = true;
        }
        if let Some((index, args)) = &mut self.call {
            match args.push(&increments) {
                Some(text) => {
                    self.assembly.delta(*index, Delta::Arguments { text });
                }
                None => self.broken = true,
            }
            let signature = reader.take(&reader.name("thoughtSignature"), sealed(ORIGIN));
            if let Some(signature) = signature {
                self.assembly.delta(*index, Delta::Signature { signature });
            }
        }
        if !more && !increments.iter().any(continues) {
            self.finish_call();
        }
        Ok(Slot::Object(reader.finish()))
    }

    fn finish_call(&mut self) {
        let Some((index, args)) = self.call.take() else {
            return;
        };
        match args.finish() {
            Some(text) => {
                self.assembly.delta(index, Delta::Arguments { text });
                self.assembly.close(index, None);
            }
            None => self.broken = true,
        }
    }

    /// Adds citations and scores to the text that they are about.
    fn annotate(&mut self, candidate: &mut Reader, places: Vec<Place>) {
        let about_text = ["groundingMetadata", "citationMetadata", "logprobsResult"];
        if !about_text
            .iter()
            .any(|name| candidate.has(&candidate.name(name)))
        {
            return;
        }
        let texts = (0..self.nodes).filter_map(|index| match &self.assembly.node(index).kind {
            Kind::Text(text) => Some((index, text)),
            _ => None,
        });
        let answer = Answer {
            texts: texts.collect(),
            parts: places,
            framed: true,
        };
        let mut search = None;
        let citations =
            annotations::read_citations(candidate, &answer, &mut self.chunks, &mut search);
        let logprobs = annotations::read_logprobs(candidate, &answer);
        let mut facts: BTreeMap<u32, (Vec<_>, Vec<_>)> = BTreeMap::new();
        for (node, citation) in citations {
            facts.entry(node).or_default().0.push(citation);
        }
        for (node, scores) in logprobs {
            facts.entry(node).or_default().1.extend(scores);
        }
        for (node, (citations, logprobs)) in facts {
            self.assembly.amend(node, citations, logprobs);
        }
        if let Some(mut node) = search {
            self.searched = true;
            node.msg = self.message;
            self.nodes = self.assembly.before_parts(node) + 1;
        }
    }

    fn break_off(&mut self) {
        self.assembly.error(ApiError {
            code: Some("upstream_invalid_response".into()),
            message: Some("the upstream sent arguments that are not valid".into()),
            ..ApiError::default()
        });
    }
}

impl DecodeStream for StreamDecoder {
    fn push(&mut self, name: Option<&str>, data: Value) -> Vec<StreamEvent> {
        if self.assembly.has_ended() {
            return Vec::new();
        }
        let Value::Object(frame) = data else {
            self.assembly.push(EventKind::Opaque {
                origin: ORIGIN,
                name: String::new(),
                data,
            });
            return self.assembly.take(ORIGIN, name, None);
        };
        let mut reader = Reader::new(frame);
        if let Some(error) = reader.take("error", read_error) {
            self.assembly.error(error);
            return self.assembly.take(ORIGIN, name, Some(reader.finish()));
        }
        let known = self.head.clone();
        read_head(&mut reader, &mut self.head);
        if !self.assembly.has_started() || self.head != known {
            self.assembly.head(self.head.clone());
        }
        let candidates = reader.peek("candidates").and_then(Value::as_array);
        let first = |candidate: &Value| candidate.is_object() && is_first(candidate.get("index"));
        if candidates.is_some_and(|candidates| candidates.iter().any(first)) {
            let mut taken = false;
            reader.list("candidates", |candidate| match candidate {
                Value::Object(object) if !taken && is_first(object.get("index")) => {
                    taken = true;
                    let mut reader = Reader::new(object);
                    self.candidate(&mut reader);
                    Ok(((), Slot::Object(reader.finish())))
                }
                other => Err(other),
            });
        }
        if self.end.is_none() && blocked(&reader).is_some() {
            self.end = Some(blocked_end());
        }
        if let Some(usage) = reader.take(&reader.name("usageMetadata"), usage::read) {
            self.usage = Some(usage.clone());
            self.assembly.push(EventKind::Usage {
                usage: Box::new(usage),
            });
        }
        if self.broken {
            self.break_off();
        }
        self.assembly.take(ORIGIN, name, Some(reader.finish()))
    }

    fn finish(&mut self) -> Vec<StreamEvent> {
        if self.assembly.has_ended() {
            return Vec::new();
        }
        let Some(mut end) = self.end.take() else {
            return self.assembly.disconnected();
        };
        self.finish_call();
        self.close_open();
        if self.broken {
            self.break_off();
            return self.assembly.take(ORIGIN, None, None);
        }
        if end.finish == Some(FinishReason::Stop) && self.has_calls {
            end.finish = Some(FinishReason::ToolCalls);
        }
        end.usage = self.usage.take();
        let mut output = self.assembly.streamed(0..self.nodes);
        if self.searched {
            let at = super::search::position(output.iter().map(|entry| &entry.node));
            output[at..].sort_by_key(|entry| !matches!(&entry.node.kind, Kind::BuiltinCall(call) if call.search.is_some()));
        }
        self.assembly.done(output, end);
        self.assembly.take(ORIGIN, None, None)
    }
}
