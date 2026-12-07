//! Assistant text segments with their citations and logprobs, refusal, and generated audio.

use super::reasoning::snapshot_suffix;
use super::state::ChatStreamState;
use crate::error::AppResult;
use crate::urp::{
    AudioSource, CHAT_MESSAGE_AUDIO_EXTRA_KEY, Citation, MediaMetadata, Node, NodeDelta,
    NodeHeader, OrdinaryRole, ProviderProtocol, TokenLogprob, is_internal_key,
    synthetic_message_id,
};
use serde_json::{Map, Value};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct TextState {
    /// All streamed message text across segments; a terminal snapshot extends it by suffix.
    pub(super) all: String,
    /// Byte offset in `all` where the open segment starts.
    pub(super) segment_start: usize,
    pub(super) open: Option<u32>,
    /// Logprobs and citations of the open segment.
    pub(super) logprobs: Option<Vec<TokenLogprob>>,
    pub(super) citations: Vec<Citation>,
}

pub(super) struct RefusalState {
    pub(super) node_index: u32,
    content: String,
    logprobs: Option<Vec<TokenLogprob>>,
}

impl RefusalState {
    pub(super) fn into_node(self) -> Node {
        Node::Refusal {
            logprobs: self.logprobs,
            id: None,
            content: self.content,
            extra_body: HashMap::new(),
        }
    }
}

/// Message `audio` members accumulated across deltas: `data` and `transcript` concatenate,
/// other members take their latest value.
pub(super) struct AudioState {
    pub(super) node_index: u32,
    fields: Map<String, Value>,
}

impl AudioState {
    /// The audio node, or `None` when no member arrived. `mime` is the requested format's type.
    pub(super) fn into_node(self, mime: Option<&str>) -> Option<Node> {
        let mut node = crate::urp::decode::openai_chat::parse_chat_message_audio_node(
            &Value::Object(self.fields),
        )?;
        if let Node::Audio {
            source: AudioSource::Base64 { media_type, .. },
            ..
        } = &mut node
            && let Some(mime) = mime
        {
            *media_type = mime.to_string();
        }
        Some(node)
    }
}

impl ChatStreamState<'_> {
    async fn text_node(&mut self) -> AppResult<u32> {
        if let Some(node_index) = self.text.open {
            return Ok(node_index);
        }
        let header = NodeHeader::Text {
            citations: Vec::new(),
            signature: None,
            id: None,
            role: OrdinaryRole::Assistant,
            phase: self.phase.clone(),
        };
        let node_index = self.start_node(header, HashMap::new()).await?;
        self.text.open = Some(node_index);
        Ok(node_index)
    }

    /// Appends assistant text to the open text segment, opening one when needed.
    pub(super) async fn push_text(
        &mut self,
        text: &str,
        logprobs: Option<Vec<TokenLogprob>>,
    ) -> AppResult<()> {
        if text.is_empty() {
            return Ok(());
        }
        self.close_reasoning().await?;
        self.close_refusal().await?;
        crate::urp::logprobs::append(&mut self.text.logprobs, &logprobs);
        let node_index = self.text_node().await?;
        self.text.all.push_str(text);
        self.pending_visible_output_bytes += text.len() as u64;
        let extra_body = self.take_delta_extra();
        self.send_delta(
            node_index,
            NodeDelta::Text {
                logprobs,
                citations: Vec::new(),
                signature: None,
                content: text.to_string(),
            },
            extra_body,
        )
        .await
    }

    pub(super) async fn on_annotations(&mut self, annotations: &[Value]) -> AppResult<()> {
        let citations =
            crate::urp::citations::decode(annotations.to_vec(), ProviderProtocol::ChatCompletion);
        let completed_chars = self
            .text
            .all
            .get(..self.text.segment_start)
            .unwrap_or_default()
            .chars()
            .count() as u64;
        let (live, completed) = place_chat_citations(citations, completed_chars, &mut self.closed);
        for (node_index, citation) in completed {
            self.send(crate::urp::citations::chat_annotations_control(
                node_index,
                &[citation],
            ))
            .await?;
        }
        // Citations that all belong to completed segments must not open an empty node.
        if annotations.is_empty() || !live.is_empty() {
            if self.text.open.is_none() {
                self.close_reasoning().await?;
                self.close_refusal().await?;
            }
            let node_index = self.text_node().await?;
            self.text.citations.extend(live.iter().cloned());
            self.send_delta(
                node_index,
                NodeDelta::Text {
                    logprobs: None,
                    citations: live,
                    signature: None,
                    content: String::new(),
                },
                HashMap::new(),
            )
            .await?;
        }
        Ok(())
    }

    pub(super) async fn push_refusal(
        &mut self,
        refusal: &str,
        logprobs: Option<Vec<TokenLogprob>>,
    ) -> AppResult<()> {
        if refusal.is_empty() {
            return Ok(());
        }
        self.close_reasoning().await?;
        self.close_text().await?;
        let node_index = match self.refusal.as_ref().map(|state| state.node_index) {
            Some(node_index) => node_index,
            None => {
                self.start_node(NodeHeader::Refusal { id: None }, HashMap::new())
                    .await?
            }
        };
        let state = self.refusal.get_or_insert_with(|| RefusalState {
            node_index,
            content: String::new(),
            logprobs: None,
        });
        crate::urp::logprobs::append(&mut state.logprobs, &logprobs);
        state.content.push_str(refusal);
        let extra_body = self.take_delta_extra();
        self.send_delta(
            node_index,
            NodeDelta::Refusal {
                logprobs,
                content: refusal.to_string(),
            },
            extra_body,
        )
        .await
    }

    pub(super) async fn close_refusal(&mut self) -> AppResult<()> {
        if let Some(refusal) = self.refusal.take() {
            let node_index = refusal.node_index;
            let node = refusal.into_node();
            self.closed.push((node_index, node.clone()));
            self.send_done(node_index, node).await?;
        }
        Ok(())
    }

    pub(super) fn refusal_suffix<'s>(&self, mut snapshot: &'s str) -> Option<&'s str> {
        for (_, node) in &self.closed {
            if let Node::Refusal { content, .. } = node {
                snapshot = snapshot.strip_prefix(content.as_str())?;
            }
        }
        if let Some(refusal) = &self.refusal {
            snapshot = snapshot.strip_prefix(refusal.content.as_str())?;
        }
        (!snapshot.is_empty()).then_some(snapshot)
    }

    /// Streams generated `message.audio`: `data` and `transcript` as fragments (a snapshot
    /// contributes only its suffix), and the reference identity with the first payload.
    pub(super) async fn on_audio(
        &mut self,
        audio: &Map<String, Value>,
        snapshot: bool,
    ) -> AppResult<()> {
        if audio.is_empty() {
            return Ok(());
        }
        let node_index = match self.audio.as_ref().map(|state| state.node_index) {
            Some(node_index) => node_index,
            None => {
                self.close_reasoning().await?;
                let header = NodeHeader::Audio {
                    metadata: MediaMetadata {
                        generated_audio: true,
                        media_type: self.audio_mime.map(str::to_string),
                        reference_id: audio.get("id").and_then(Value::as_str).map(str::to_owned),
                        expires_at: audio.get("expires_at").and_then(Value::as_i64),
                        ..Default::default()
                    },
                    id: None,
                    role: OrdinaryRole::Assistant,
                };
                let shape =
                    HashMap::from([(CHAT_MESSAGE_AUDIO_EXTRA_KEY.to_string(), Value::Bool(true))]);
                self.start_node(header, shape).await?
            }
        };
        let fields = &mut self
            .audio
            .get_or_insert_with(|| AudioState {
                node_index,
                fields: Map::new(),
            })
            .fields;
        let had_payload = fields.contains_key("data") || fields.contains_key("transcript");
        let new_identity = ["id", "expires_at"].iter().any(|key| {
            audio
                .get(*key)
                .is_some_and(|value| fields.get(*key) != Some(value))
        });
        let mut data = None;
        let mut transcript = None;
        for (key, value) in audio {
            let slot = match key.as_str() {
                "data" => &mut data,
                "transcript" => &mut transcript,
                _ => {
                    if !is_internal_key(key) {
                        fields.insert(key.clone(), value.clone());
                    }
                    continue;
                }
            };
            let Value::String(chunk) = value else {
                continue;
            };
            let fragment = match fields.get_mut(key) {
                Some(Value::String(accumulated)) => {
                    let fragment = if snapshot {
                        let Some(suffix) = snapshot_suffix(accumulated, chunk) else {
                            continue;
                        };
                        suffix
                    } else {
                        chunk.as_str()
                    };
                    accumulated.push_str(fragment);
                    fragment
                }
                _ => {
                    fields.insert(key.clone(), value.clone());
                    chunk.as_str()
                }
            };
            *slot = Some(fragment).filter(|fragment| !fragment.is_empty());
        }
        // Without data or transcript the message audio can still end as a reference-only
        // provider item, so its identity alone does not stream before a payload.
        if data.is_none() && transcript.is_none() && !(had_payload && new_identity) {
            return Ok(());
        }
        let identity: &Map<String, Value> = if had_payload { audio } else { fields };
        let delta = NodeDelta::Audio {
            metadata: Box::new(MediaMetadata {
                generated_audio: true,
                reference_id: identity
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                expires_at: identity.get("expires_at").and_then(Value::as_i64),
                transcript: transcript.map(str::to_owned),
                ..Default::default()
            }),
            source: AudioSource::Base64 {
                media_type: self.audio_mime.unwrap_or("audio/unknown").to_owned(),
                data: data.unwrap_or_default().to_owned(),
            },
        };
        let extra = self.take_delta_extra();
        self.send_delta(node_index, delta, extra).await
    }

    /// PC7h: completes the open text segment.
    pub(super) async fn close_text(&mut self) -> AppResult<()> {
        let Some(node_index) = self.text.open.take() else {
            return Ok(());
        };
        let node = self.take_text_segment();
        self.text.segment_start = self.text.all.len();
        self.closed.push((node_index, node.clone()));
        self.send_done(node_index, node).await
    }

    /// The open text segment as a node; takes the segment's logprobs and citations.
    pub(super) fn take_text_segment(&mut self) -> Node {
        Node::Text {
            logprobs: self.text.logprobs.take(),
            citations: std::mem::take(&mut self.text.citations),
            signature: None,
            id: Some(synthetic_message_id()),
            role: OrdinaryRole::Assistant,
            content: self
                .text
                .all
                .get(self.text.segment_start..)
                .unwrap_or_default()
                .to_string(),
            phase: self.phase.clone(),
            cache_breakpoint: None,
            extra_body: HashMap::new(),
        }
    }
}

/// PC7h: Chat annotation ranges are message-global and URP text citations are node-local.
/// `completed_chars` is the character length of the completed segments. Returns the citations
/// of the open segment, then the node-local citations whose range lies wholly inside a
/// completed segment; those also join that segment's terminal node.
fn place_chat_citations(
    citations: Vec<Citation>,
    completed_chars: u64,
    closed: &mut [(u32, Node)],
) -> (Vec<Citation>, Vec<(u32, Citation)>) {
    if completed_chars == 0 {
        return (citations, Vec::new());
    }
    let mut live = Vec::with_capacity(citations.len());
    let mut completed = Vec::new();
    for mut citation in citations {
        match &mut citation.answer_range {
            Some(range) if range.end <= completed_chars && range.start < completed_chars => {
                let mut segment_end = 0u64;
                let owner = closed.iter_mut().find_map(|(node_index, node)| {
                    let Node::Text {
                        content, citations, ..
                    } = node
                    else {
                        return None;
                    };
                    let segment_start = segment_end;
                    segment_end += content.chars().count() as u64;
                    (range.start < segment_end).then_some((
                        *node_index,
                        segment_start,
                        segment_end,
                        citations,
                    ))
                });
                if let Some((node_index, segment_start, segment_end, target)) = owner {
                    range.start -= segment_start;
                    range.end = range.end.min(segment_end) - segment_start;
                    target.push(citation.clone());
                    completed.push((node_index, citation));
                }
            }
            Some(range) => {
                range.start = range.start.saturating_sub(completed_chars);
                range.end = range.end.saturating_sub(completed_chars);
                live.push(citation);
            }
            None => live.push(citation),
        }
    }
    (live, completed)
}
