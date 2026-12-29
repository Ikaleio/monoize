//! Writes the words of a stream, piece by piece and then as a whole.

use super::events::{self, Place, Words, arguments_of, thought, words_of};
use super::repeats::words;
use super::stream_encode::{Body, OpenPart, StreamEncoder};
use super::stream_native::raw_position;
use super::{ORIGIN, citations, media, parts, typed};
use crate::urp::{
    Citation, Delta, Kind, Layout, Medium, Node, ReasoningSurface, Source, TokenLogprob,
    ToolSyntax, Unsupported,
    codec::openai::write_logprobs,
    codec::stream::apply_delta,
    codec::value::{Object, Put},
    tool_call_json::tool_call_arguments_for_wire,
};
use serde_json::{Map, Value};

impl StreamEncoder {
    pub(super) fn delta(&mut self, index: u32, delta: Delta) {
        let Some(track) = self.nodes.get_mut(&index) else {
            return;
        };
        apply_delta(&mut track.node, &delta);
        match delta {
            Delta::Text {
                text,
                logprobs,
                citations,
            } => {
                let refuses = matches!(track.node.kind, Kind::Refusal(_));
                let words = if refuses {
                    events::REFUSAL
                } else {
                    events::TEXT
                };
                if !text.is_empty() || !logprobs.is_empty() {
                    let mut members = Map::new();
                    members.put("delta", text);
                    if !refuses {
                        members.put("logprobs", write_logprobs(logprobs));
                    }
                    self.words_frame(words, "delta", index, members);
                }
                self.annotate(index, citations);
            }
            Delta::Reasoning {
                surface,
                part,
                text,
                ..
            } => {
                // The start of the item already says that the model thinks.
                if !text.is_empty() && self.open_thought(index, surface, part) {
                    let mut members = self.part_position(index, surface, part);
                    members.put("delta", text);
                    self.words_frame(thought(surface), "delta", index, members);
                }
            }
            Delta::Arguments { text } => {
                if let Some(words) = arguments_of(&track.node.kind)
                    && !text.is_empty()
                {
                    let mut members = Map::new();
                    members.put("delta", wire_arguments(&track.node, text));
                    self.words_frame(words, "delta", index, members);
                }
            }
            Delta::Preview {
                index: position,
                source: Source::Inline { data },
                media_type,
            } => {
                let mut members = Map::new();
                members.put("partial_image_index", position);
                members.put("partial_image_b64", data);
                let format = media_type.as_deref().and_then(media::image_format);
                members.put_some("output_format", format);
                self.node_frame(events::PREVIEW, index, members);
            }
            Delta::Recording { data } => {
                let mut members = Map::new();
                members.put("delta", data);
                if let Kind::Media(media) = &track.node.kind {
                    members.put_some("media_type", media.media_type.as_deref());
                }
                self.node_frame(events::RECORDING, index, members);
            }
            Delta::Transcript { text } => {
                let mut members = Map::new();
                members.put("delta", text);
                self.node_frame(events::TRANSCRIPT, index, members);
            }
            Delta::Opaque {
                origin: ORIGIN,
                name,
                data: Value::Object(data),
            } => {
                let event = name.strip_prefix(events::PREFIX).unwrap_or(&name);
                self.node_frame(event, index, data);
            }
            Delta::ReasoningPartDone { surface, part } => {
                if track.open.is_some_and(|open| open.at == (surface, part)) {
                    self.close_thought(index);
                }
            }
            // The end of the node says these.
            Delta::Sealed { .. }
            | Delta::Signature { .. }
            | Delta::Generated { .. }
            | Delta::Summary { .. }
            | Delta::Preview { .. }
            | Delta::Opaque { .. } => {}
        }
    }

    fn words_frame(&mut self, words: Words, step: &str, index: u32, members: Object) {
        self.node_frame(&format!("{}.{step}", words.subject), index, members);
    }

    /// Adds facts about words that the client has.
    pub(super) fn amend(
        &mut self,
        index: u32,
        citations: &[Citation],
        logprobs: Vec<TokenLogprob>,
    ) {
        if let Some(track) = self.nodes.get_mut(&index)
            && let Kind::Text(text) = &mut track.node.kind
        {
            text.citations.extend_from_slice(citations);
            text.logprobs.extend(logprobs);
        }
    }

    pub(super) fn annotate(&mut self, index: u32, more: Vec<Citation>) {
        let Some(track) = self.nodes.get(&index) else {
            return;
        };
        if track.is_done || self.items[track.item].done {
            return;
        }
        let held = match &track.node.kind {
            Kind::Text(text) => text.citations.len(),
            _ => 0,
        };
        let first = held.saturating_sub(more.len());
        let written = citations::write_all(more, &mut self.losses);
        for (position, annotation) in (first..).zip(written) {
            let mut members = Map::new();
            members.put("annotation_index", position);
            members.put("annotation", annotation);
            self.node_frame(events::ANNOTATION, index, members);
        }
    }

    /// Starts a part of a thought, and returns whether it can take words.
    pub(super) fn open_thought(
        &mut self,
        index: u32,
        surface: ReasoningSurface,
        part: u32,
    ) -> bool {
        let Some(track) = self.nodes.get(&index) else {
            return false;
        };
        if let Some(open) = track.open.filter(|open| open.at == (surface, part)) {
            return !open.told;
        }
        if track.closed.contains(&(surface, part)) {
            // Only the end of the item can still say it.
            return false;
        }
        self.close_thought(index);
        let mut members = self.part_position(index, surface, part);
        members.put("part", thought_part(surface, ""));
        let event = match surface {
            ReasoningSurface::Text => events::PART_ADDED,
            ReasoningSurface::Summary => events::SUMMARY_ADDED,
        };
        self.node_frame(event, index, members);
        if let Some(track) = self.nodes.get_mut(&index) {
            track.open = Some(OpenPart {
                at: (surface, part),
                told: false,
                started: true,
            });
        }
        true
    }

    pub(super) fn close_thought(&mut self, index: u32) {
        let Some(track) = self.nodes.get_mut(&index) else {
            return;
        };
        let Some(OpenPart { at, told, started }) = track.open.take() else {
            return;
        };
        track.closed.push(at);
        if !started {
            return;
        }
        let (surface, part) = at;
        let text = words(&track.node, Place::Thought(surface), part).to_owned();
        let mut members = self.part_position(index, surface, part);
        members.put("part", thought_part(surface, &text));
        if !told {
            let mut whole = self.part_position(index, surface, part);
            whole.put("text", text);
            self.words_frame(thought(surface), "done", index, whole);
        }
        let event = match surface {
            ReasoningSurface::Text => events::PART_DONE,
            ReasoningSurface::Summary => events::SUMMARY_DONE,
        };
        self.node_frame(event, index, members);
    }

    /// The position of a part of a thought, after the parts of the nodes before it.
    fn part_position(&self, index: u32, surface: ReasoningSurface, part: u32) -> Object {
        let track = self.nodes.get(&index);
        let nodes: &[u32] = match track.map(|track| &self.items[track.item].body) {
            Some(Body::Nodes(nodes)) => nodes,
            _ => &[],
        };
        let before = nodes.iter().take_while(|other| **other != index);
        let before = before.filter_map(|other| match &self.nodes.get(other)?.node.kind {
            Kind::Reasoning(thought) => Some(match surface {
                ReasoningSurface::Text => thought.text.len(),
                ReasoningSurface::Summary => thought.summary.len(),
            }),
            _ => None,
        });
        let mut members = Map::new();
        members.put(
            events::position_of(surface),
            before.sum::<usize>() as u64 + u64::from(part),
        );
        members
    }

    /// Repeats all words of a text or a call, unless the client already got them so.
    pub(super) fn tell_words(&mut self, index: u32) {
        let Some(track) = self.nodes.get_mut(&index) else {
            return;
        };
        if std::mem::replace(&mut track.told, true) {
            return;
        }
        let mut members = Map::new();
        let subject = match &track.node.kind {
            Kind::Text(text) => {
                members.put("text", text.text.as_str());
                members.put("logprobs", write_logprobs(text.logprobs.clone()));
                events::TEXT
            }
            Kind::Refusal(refusal) => {
                members.put("refusal", refusal.text.as_str());
                events::REFUSAL
            }
            kind => {
                let Some(subject) = arguments_of(kind) else {
                    return;
                };
                let whole = words(&track.node, Place::Arguments, 0).to_owned();
                members.put(
                    subject.whole,
                    match whole.is_empty() {
                        true if is_foreign_call(&track.node) => "{}".to_owned(),
                        _ => wire_arguments(&track.node, whole),
                    },
                );
                subject
            }
        };
        self.words_frame(subject, "done", index, members);
    }

    /// Remembers how far a frame of the provider has told a node.
    pub(super) fn note(&mut self, index: u32, event: &str, layout: &Layout) {
        let Some(track) = self.nodes.get_mut(&index) else {
            return;
        };
        let at = |surface| {
            let part = raw_position(layout, events::position_of(surface));
            (surface, part.unwrap_or(0) as u32)
        };
        if let Some((words, whole)) = words_of(event) {
            let Place::Thought(surface) = words.place else {
                track.told = whole;
                return;
            };
            let at = at(surface);
            let started = track.open.is_some_and(|open| open.at == at && open.started);
            track.open = Some(OpenPart {
                at,
                told: whole,
                started,
            });
            return;
        }
        if !matches!(track.node.kind, Kind::Reasoning(_)) {
            return;
        }
        let at = match event {
            events::PART_ADDED | events::PART_DONE => at(ReasoningSurface::Text),
            events::SUMMARY_ADDED | events::SUMMARY_DONE => at(ReasoningSurface::Summary),
            _ => return,
        };
        track.open = None;
        if matches!(event, events::PART_DONE | events::SUMMARY_DONE) {
            track.closed.push(at);
        } else {
            track.open = Some(OpenPart {
                at,
                told: false,
                started: true,
            });
        }
    }

    /// Ends a part of a message.
    pub(super) fn close_part(&mut self, index: u32) -> Result<(), Unsupported> {
        self.tell_words(index);
        let Some(track) = self.nodes.get(&index) else {
            return Ok(());
        };
        if let Kind::Media(media) = &track.node.kind
            && media.medium == Medium::Audio
        {
            let speaks = media.generated.as_ref().and_then(|g| g.transcript.as_ref());
            let speaks = speaks.is_some();
            self.node_frame("audio.done", index, Map::new());
            if speaks {
                self.node_frame("audio.transcript.done", index, Map::new());
            }
        }
        let mut written = Vec::new();
        if let Some(track) = self.nodes.get(&index) {
            parts::write(track.node.clone(), &mut written, &mut self.losses)?;
        }
        let mut members = Map::new();
        members.put_some("part", written.pop());
        self.node_frame(events::PART_DONE, index, members);
        Ok(())
    }
}

/// Clients such as Codex read a whole number as an integer only.
fn wire_arguments(node: &Node, text: String) -> String {
    match is_foreign_call(node) {
        true => tool_call_arguments_for_wire(text),
        false => text,
    }
}

/// Whether another protocol wrote the call, whose arguments are JSON.
fn is_foreign_call(node: &Node) -> bool {
    let is_function =
        matches!(&node.kind, Kind::ToolCall(call) if call.syntax == ToolSyntax::Function);
    is_function && node.layout(ORIGIN).is_none()
}

fn thought_part(surface: ReasoningSurface, text: &str) -> Object {
    let mut part = typed(match surface {
        ReasoningSurface::Text => "reasoning_text",
        ReasoningSurface::Summary => "summary_text",
    });
    part.put("text", text);
    part
}
