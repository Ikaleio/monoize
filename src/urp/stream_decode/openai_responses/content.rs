//! Message content: content parts, text, refusal, and audio deltas, and annotations.

use super::merge::{fold_snapshot, preserve_generated_audio};
use super::nodes::{node_extra, part_node, start_header, string_member, wire_extra};
use super::state::ResponsesStreamDecoder;
use crate::urp::{
    AudioSource, Citation, MediaMetadata, Node, NodeDelta, OrdinaryRole, ProviderProtocol,
    RESPONSES_CONTENT_PART_SHAPE_KEY, RESPONSES_EVENT_FIELDS_EXTRA_KEY, UrpStreamEvent,
};
use serde_json::Value;
use std::collections::HashMap;

pub(super) fn content_index(data: &Value) -> u64 {
    data.get("content_index")
        .or_else(|| data.get("part_index"))
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

fn delta_text(data: &Value) -> &str {
    data.get("delta")
        .and_then(Value::as_str)
        .or_else(|| data.get("text").and_then(Value::as_str))
        .unwrap_or_default()
}

/// Members of a native delta event that the downstream delta event repeats unchanged.
fn delta_wire_members(data: &Value) -> HashMap<String, Value> {
    ["obfuscation", "phase"]
        .into_iter()
        .filter_map(|key| data.get(key).map(|value| (key.to_string(), value.clone())))
        .collect()
}

/// The native text part that opened the node had no `logprobs` member. Keep presence only:
/// the typed scores stay on the node.
fn mark_part_without_logprobs(extra: &mut HashMap<String, Value>) {
    let fields = extra
        .entry(RESPONSES_EVENT_FIELDS_EXTRA_KEY.into())
        .or_default();
    fields["response.content_part.added"]["logprobs"] = Value::Bool(false);
}

/// A content part belongs to the item's reasoning node when it is reasoning text or the item
/// is a reasoning item.
fn is_reasoning_part(
    decoder: &mut ResponsesStreamDecoder,
    output_index: u64,
    part: &Value,
) -> bool {
    part.get("type").and_then(Value::as_str) == Some("reasoning_text")
        || decoder.item(output_index).is_reasoning()
}

/// Independently padded chunks must be joined as bytes, not with interior Base64 padding.
fn append_audio_bytes(data: &mut String, chunk: &str) {
    use base64::{Engine, engine::general_purpose::STANDARD};
    if data.ends_with('=')
        && let Some(tail) = data.len().checked_sub(4)
        && let Some(quartet) = data.get(tail..)
        && let Ok(mut bytes) = STANDARD.decode(quartet)
        && STANDARD.decode_vec(chunk, &mut bytes).is_ok()
    {
        data.truncate(tail);
        STANDARD.encode_string(bytes, data);
    } else {
        data.push_str(chunk);
    }
}

fn text_content(node: &Node) -> Option<&str> {
    match node {
        Node::Text { content, .. } | Node::Refusal { content, .. } => Some(content),
        _ => None,
    }
}

/// The delta of `suffix`, the end of the text of `node` that no delta carried. Token scores
/// align with the whole text only.
fn suffix_delta(node: &Node, suffix: String) -> Option<NodeDelta> {
    match node {
        Node::Text {
            logprobs, content, ..
        } => Some(NodeDelta::Text {
            logprobs: (suffix.len() == content.len())
                .then(|| logprobs.clone())
                .flatten(),
            citations: Vec::new(),
            signature: None,
            content: suffix,
        }),
        Node::Refusal {
            logprobs, content, ..
        } => Some(NodeDelta::Refusal {
            logprobs: (suffix.len() == content.len())
                .then(|| logprobs.clone())
                .flatten(),
            content: suffix,
        }),
        _ => None,
    }
}

impl ResponsesStreamDecoder {
    /// Merges a part snapshot and sends only the text that earlier snapshots and deltas did
    /// not send.
    pub(super) fn record_part_snapshot(
        &mut self,
        output_index: u64,
        content_index: u64,
        mut node: Node,
        events: &mut Vec<UrpStreamEvent>,
    ) {
        let item = self.item(output_index);
        if !matches!(node, Node::ProviderItem { .. }) && node.id().is_none() {
            node.set_id(Some(item.message_id()));
        }
        let slot = item.content.entry(content_index).or_default();
        if slot.done {
            preserve_generated_audio(slot.node.as_ref(), &mut node);
            if !text_content(&node).is_some_and(str::is_empty) {
                slot.node = Some(node);
            }
            return;
        }
        // An audio part stub alone does not establish that this is generated output.
        // Wait for a live audio delta or a complete static part before announcing its kind.
        if slot.node_index.is_none() && matches!(node, Node::Audio { .. }) {
            slot.node = Some(node);
            return;
        }
        let previous = slot.node.take();
        let node_index = match slot.node_index {
            Some(index) => index,
            None => {
                let mut extra_body = node_extra(&node).clone();
                if matches!(node, Node::Text { logprobs: None, .. }) {
                    mark_part_without_logprobs(&mut extra_body);
                }
                self.start_content_node(
                    output_index,
                    content_index,
                    start_header(&node),
                    extra_body,
                    events,
                )
            }
        };
        preserve_generated_audio(previous.as_ref(), &mut node);
        let mut suffix = None;
        if let Node::Text { content, .. } | Node::Refusal { content, .. } = &mut node {
            let mut streamed = match previous {
                Some(Node::Text { content, .. } | Node::Refusal { content, .. }) => content,
                _ => String::new(),
            };
            suffix = fold_snapshot(&mut streamed, content);
            *content = streamed;
        }
        if let Some(delta) = suffix.and_then(|suffix| suffix_delta(&node, suffix)) {
            events.push(UrpStreamEvent::NodeDelta {
                node_index,
                delta,
                usage: None,
                extra_body: HashMap::new(),
            });
        }
        self.item(output_index)
            .content
            .entry(content_index)
            .or_default()
            .node = Some(node);
    }

    /// The node of one message content part with the message's id, phase, and citations.
    fn message_part_node(&mut self, output_index: u64, content_index: u64, part: &Value) -> Node {
        let slot = self.item(output_index);
        let mut node = part_node(part, slot.role(), Some(slot.message_id()));
        match &mut node {
            Node::ProviderItem { id, extra_body, .. } => {
                *id = string_member(part, "id");
                extra_body.insert(
                    RESPONSES_CONTENT_PART_SHAPE_KEY.to_string(),
                    Value::Bool(true),
                );
            }
            Node::Text {
                phase, citations, ..
            } => {
                phase.clone_from(&slot.phase);
                *citations = slot.citations_for(content_index);
            }
            _ => {}
        }
        node
    }

    pub(super) fn on_part_added(&mut self, data: &Value) -> Vec<UrpStreamEvent> {
        let Some(part) = data.get("part") else {
            return Vec::new();
        };
        let output_index = self.output_index(data);
        let content_index = content_index(data);
        let item = self.item(output_index);
        item.set_id(data.get("item_id").and_then(Value::as_str));
        item.record_part_citations(part, content_index);
        if is_reasoning_part(self, output_index, part) {
            return self.reasoning_part_snapshot(data, part);
        }
        let node = self.message_part_node(output_index, content_index, part);
        let mut events = Vec::new();
        self.record_part_snapshot(output_index, content_index, node, &mut events);
        events
    }

    pub(super) fn on_part_done(&mut self, data: &Value) -> Vec<UrpStreamEvent> {
        let Some(part) = data.get("part") else {
            return Vec::new();
        };
        let output_index = self.output_index(data);
        let content_index = content_index(data);
        self.item(output_index)
            .record_part_citations(part, content_index);
        if is_reasoning_part(self, output_index, part) {
            return self.reasoning_part_snapshot(data, part);
        }
        let node = self.message_part_node(output_index, content_index, part);
        let mut events = Vec::new();
        self.record_part_snapshot(output_index, content_index, node, &mut events);
        self.complete_content(output_index, content_index, &mut events);
        events
    }

    /// The node index of a content part, starting the part from its accumulated node when no
    /// event did.
    pub(super) fn ensure_content_started(
        &mut self,
        output_index: u64,
        content_index: u64,
        events: &mut Vec<UrpStreamEvent>,
    ) -> Option<u32> {
        let slot = self.item(output_index).content.get(&content_index)?;
        if let Some(node_index) = slot.node_index {
            return Some(node_index);
        }
        let node = slot.node.as_ref()?;
        let header = start_header(node);
        let extra_body = node_extra(node).clone();
        Some(self.start_content_node(output_index, content_index, header, extra_body, events))
    }

    /// Folds one text, refusal, or annotation event into the accumulated node of its part.
    fn accumulate_content(&mut self, event_name: &str, data: &Value) {
        let content_index = content_index(data);
        let refusal = event_name.starts_with("response.refusal.");
        let slot = self.item(self.output_index(data));
        slot.set_id(data.get("item_id").and_then(Value::as_str));
        let citations = slot.citations_for(content_index);
        if slot
            .content
            .get(&content_index)
            .is_none_or(|content| content.node.is_none())
        {
            let id = Some(slot.message_id());
            let node = if refusal {
                Node::Refusal {
                    logprobs: None,
                    id,
                    content: String::new(),
                    extra_body: HashMap::new(),
                }
            } else {
                Node::Text {
                    logprobs: None,
                    citations: Vec::new(),
                    signature: None,
                    id,
                    role: slot.role(),
                    content: String::new(),
                    phase: slot.phase.clone(),
                    cache_breakpoint: None,
                    extra_body: HashMap::new(),
                }
            };
            slot.content.entry(content_index).or_default().node = Some(node);
        }
        let content = slot.content.entry(content_index).or_default();
        if event_name == "response.output_text.done"
            && let Some(phase) = string_member(data, "phase")
        {
            content.done_phase = Some(phase);
        }
        match content.node.as_mut() {
            Some(Node::Text {
                logprobs,
                content,
                citations: stored,
                phase,
                ..
            }) => {
                if event_name == "response.output_text.delta" {
                    content.push_str(delta_text(data));
                    crate::urp::logprobs::append(
                        logprobs,
                        &crate::urp::logprobs::decode(data.get("logprobs")),
                    );
                } else if event_name == "response.output_text.done"
                    && let Some(scores) = crate::urp::logprobs::decode(data.get("logprobs"))
                {
                    *logprobs = Some(scores);
                }
                if phase.is_none() {
                    *phase = string_member(data, "phase");
                }
                *stored = citations;
            }
            Some(Node::Refusal { content, .. })
                if refusal && event_name == "response.refusal.delta" =>
            {
                content.push_str(
                    data.get("delta")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                );
            }
            _ => {}
        }
    }

    pub(super) fn on_content_done(
        &mut self,
        event_name: &str,
        data: &Value,
    ) -> Vec<UrpStreamEvent> {
        let output_index = self.output_index(data);
        let content_index = content_index(data);
        self.accumulate_content(event_name, data);
        let mut events = Vec::new();
        let Some(node_index) =
            self.ensure_content_started(output_index, content_index, &mut events)
        else {
            return events;
        };
        let slot = self
            .item(output_index)
            .content
            .get_mut(&content_index)
            .unwrap();
        if slot.done {
            return events;
        }
        let Some(node) = &mut slot.node else {
            return events;
        };
        let (text, field) = match node {
            Node::Text { content, .. } => (content, "text"),
            Node::Refusal { content, .. } => (content, "refusal"),
            _ => return events,
        };
        let suffix = data
            .get(field)
            .and_then(Value::as_str)
            .and_then(|snapshot| fold_snapshot(text, snapshot));
        if let Some(delta) = suffix.and_then(|suffix| suffix_delta(node, suffix)) {
            events.push(UrpStreamEvent::NodeDelta {
                node_index,
                delta,
                usage: None,
                extra_body: delta_wire_members(data),
            });
        }
        events
    }

    pub(super) fn on_text_delta(&mut self, data: &Value) -> Vec<UrpStreamEvent> {
        let output_index = self.output_index(data);
        let content_index = content_index(data);
        if let Some(extra) = self.pending_request_envelope.take() {
            self.item(output_index).extra = extra;
        }
        self.accumulate_content("response.output_text.delta", data);
        let logprobs = crate::urp::logprobs::decode(data.get("logprobs"));
        // Event-only wire members stay off the node start, whose extras reach the item.
        let mut extra_body = wire_extra(
            data,
            &[
                "type",
                "sequence_number",
                "delta",
                "text",
                "output_index",
                "content_index",
                "part_index",
                "item_id",
                "logprobs",
                "phase",
                "obfuscation",
                "agent",
            ],
        );
        let slot = self.item(output_index);
        for (key, value) in &slot.extra {
            extra_body
                .entry(key.clone())
                .or_insert_with(|| value.clone());
        }
        let started = slot
            .content
            .get(&content_index)
            .and_then(|content| content.node_index);
        let mut events = Vec::new();
        let node_index = match started {
            Some(node_index) => node_index,
            None => {
                if slot.extra.is_empty() {
                    slot.extra = extra_body.clone();
                }
                let node = Node::Text {
                    logprobs: logprobs.clone(),
                    citations: Vec::new(),
                    signature: None,
                    id: Some(slot.message_id()),
                    role: slot.role(),
                    content: String::new(),
                    phase: slot.phase.clone().or_else(|| string_member(data, "phase")),
                    cache_breakpoint: None,
                    extra_body: extra_body.clone(),
                };
                self.start_content_node(
                    output_index,
                    content_index,
                    start_header(&node),
                    extra_body.clone(),
                    &mut events,
                )
            }
        };
        extra_body.extend(delta_wire_members(data));
        events.push(UrpStreamEvent::NodeDelta {
            node_index,
            delta: NodeDelta::Text {
                logprobs,
                citations: Vec::new(),
                signature: None,
                content: delta_text(data).to_string(),
            },
            usage: None,
            extra_body,
        });
        events
    }

    pub(super) fn on_refusal_delta(&mut self, data: &Value) -> Vec<UrpStreamEvent> {
        self.accumulate_content("response.refusal.delta", data);
        let mut events = Vec::new();
        let Some(node_index) =
            self.ensure_content_started(self.output_index(data), content_index(data), &mut events)
        else {
            return events;
        };
        events.push(UrpStreamEvent::NodeDelta {
            node_index,
            delta: NodeDelta::Refusal {
                logprobs: None,
                content: data
                    .get("delta")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            },
            usage: None,
            extra_body: delta_wire_members(data),
        });
        events
    }

    /// Live audio and transcript fragments. A done event adds only what no delta carried.
    pub(super) fn on_audio(&mut self, event_name: &str, data: &Value) -> Vec<UrpStreamEvent> {
        let transcript = event_name.starts_with("response.audio.transcript.");
        let done = event_name.ends_with(".done");
        let field = match (done, transcript) {
            (false, _) => "delta",
            (true, true) => "transcript",
            (true, false) => "data",
        };
        let Some(chunk) = data.get(field).and_then(Value::as_str) else {
            return Vec::new();
        };
        let output_index = self.output_index(data);
        let content_index = content_index(data);
        let reference_id = data.get("audio_id").and_then(Value::as_str);
        let expires_at = data.get("expires_at").and_then(Value::as_i64);
        let mime = data
            .get("media_type")
            .and_then(Value::as_str)
            .or_else(|| {
                data.get("format")
                    .and_then(Value::as_str)
                    .and_then(crate::urp::media::audio_mime_for_format)
            })
            .or(self.audio_mime);
        let item = self.item(output_index);
        item.set_id(data.get("item_id").and_then(Value::as_str));
        let id = item.id.get_or_insert_with(crate::urp::synthetic_message_id);
        let slot = item.content.entry(content_index).or_default();
        if slot.done {
            return Vec::new();
        }
        let node = slot.node.get_or_insert_with(|| Node::Audio {
            id: Some(id.clone()),
            metadata: MediaMetadata::default(),
            role: OrdinaryRole::Assistant,
            source: AudioSource::Base64 {
                media_type: mime.unwrap_or("audio/unknown").to_owned(),
                data: String::new(),
            },
            extra_body: HashMap::new(),
        });
        let Node::Audio {
            metadata,
            source:
                AudioSource::Base64 {
                    media_type,
                    data: bytes,
                },
            ..
        } = node
        else {
            return Vec::new();
        };
        metadata.generated_audio = true;
        if let Some(mime) = mime
            && media_type.as_str() != mime
        {
            mime.clone_into(media_type);
        }
        // The node header carries no source, so its metadata names the media type.
        if metadata.media_type.as_deref() != Some(media_type.as_str()) {
            metadata.media_type = Some(media_type.clone());
        }
        if let Some(id) = reference_id
            && metadata.reference_id.as_deref() != Some(id)
        {
            metadata.reference_id = Some(id.to_owned());
        }
        if expires_at.is_some() {
            metadata.expires_at = expires_at;
        }
        let target = if transcript {
            metadata.transcript.get_or_insert_default()
        } else {
            bytes
        };
        let fragment = if done {
            fold_snapshot(target, chunk)
        } else {
            if transcript {
                target.push_str(chunk);
            } else {
                append_audio_bytes(target, chunk);
            }
            Some(chunk.to_owned())
        };
        let Some(fragment) = fragment.filter(|fragment| !fragment.is_empty()) else {
            return Vec::new();
        };
        let (transcript, data_fragment) = if transcript {
            (Some(fragment), String::new())
        } else {
            (None, fragment)
        };
        let delta = NodeDelta::Audio {
            metadata: Box::new(MediaMetadata {
                generated_audio: true,
                reference_id: reference_id.map(str::to_owned),
                expires_at,
                transcript,
                ..Default::default()
            }),
            source: AudioSource::Base64 {
                media_type: media_type.clone(),
                data: data_fragment,
            },
        };
        let mut events = Vec::new();
        let node_index = self
            .ensure_content_started(output_index, content_index, &mut events)
            .expect("the audio part has a node");
        events.push(UrpStreamEvent::NodeDelta {
            node_index,
            delta,
            usage: None,
            extra_body: delta_wire_members(data),
        });
        events
    }

    pub(super) fn on_annotation(&mut self, data: &Value) -> Vec<UrpStreamEvent> {
        let output_index = self.output_index(data);
        let content_index = content_index(data);
        let annotation = data.get("annotation");
        if let Some(annotation) = annotation {
            let slot = self.item(output_index);
            let annotation_index = data
                .get("annotation_index")
                .and_then(Value::as_u64)
                .unwrap_or_else(|| slot.citations_for(content_index).len() as u64);
            slot.citations.insert(
                (content_index, annotation_index),
                Citation::decode(annotation.clone(), ProviderProtocol::Responses),
            );
        }
        self.accumulate_content("response.output_text.annotation.added", data);
        let mut events = Vec::new();
        let Some(node_index) =
            self.ensure_content_started(output_index, content_index, &mut events)
        else {
            return events;
        };
        events.push(UrpStreamEvent::NodeDelta {
            node_index,
            delta: NodeDelta::Text {
                logprobs: None,
                citations: annotation
                    .map(|annotation| {
                        Citation::decode(annotation.clone(), ProviderProtocol::Responses)
                    })
                    .into_iter()
                    .collect(),
                signature: None,
                content: String::new(),
            },
            usage: None,
            extra_body: HashMap::new(),
        });
        events
    }
}
