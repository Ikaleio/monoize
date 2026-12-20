//! URP stream events to Gemini `streamGenerateContent` SSE data frames (gemini-codec.spec.md
//! GEM-8 through GEM-10). Text and reasoning stream in start order; other Parts emit when
//! complete. Gemini cannot amend or retract an emitted Part, so an unrepresentable change ends
//! the stream with one native error frame.

mod nodes;
mod terminal;
mod wire;

use super::{StreamEncodeOptions, StreamEncoder};
use crate::error::{AppError, AppResult, StreamErrorDetails};
use crate::payload::sse::WireEvent as Event;
use crate::urp::decode::remove_untrusted_internal_keys;
use crate::urp::encode::gemini::{
    encode_response_checked, encode_usage_metadata, error_json, error_status,
};
use crate::urp::stream_helpers::{send_plain_sse_json, split_json_value_by_string_patch};
use crate::urp::tool_signature::SignatureProjection;
use crate::urp::{GEMINI_FRAME_KEY, UrpResponse, UrpStreamEvent, is_internal_control};
use axum::http::StatusCode;
use nodes::NodeSlot;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, VecDeque};
use tokio::sync::mpsc;
use wire::WireState;

pub(crate) struct GeminiStreamEncoder {
    tx: mpsc::Sender<Event>,
    options: StreamEncodeOptions,
    id: String,
    /// Pre-serialized suffix for plain text delta candidate frames:
    /// `}],"role":"model"},"index":0}],"modelVersion":<m>,"responseId":<id>}\n\n`
    frame_suffix: Vec<u8>,
    /// Canonical state of every announced node.
    nodes: HashMap<u32, NodeSlot>,
    /// Started nodes whose Parts may not all be on the wire yet, in start order.
    queue: VecDeque<u32>,
    /// `promptFeedback` reported a block, so a refusal may stand for the blocked prompt.
    prompt_blocked: bool,
    wire: WireState,
    /// The native candidate finished in the same frame as its last Parts.
    native_terminal: bool,
    /// A terminal frame or error frame ended the stream; later events are ignored.
    terminal: bool,
}

impl GeminiStreamEncoder {
    pub(crate) fn new(tx: mpsc::Sender<Event>, options: StreamEncodeOptions) -> Self {
        Self {
            tx,
            options,
            id: String::new(),
            frame_suffix: Vec::new(),
            nodes: HashMap::new(),
            queue: VecDeque::new(),
            prompt_blocked: false,
            wire: WireState::default(),
            native_terminal: false,
            terminal: false,
        }
    }

    fn rebuild_frame_suffix(&mut self) {
        self.frame_suffix.clear();
        self.frame_suffix
            .extend_from_slice(br#"}],"role":"model"},"index":0}],"modelVersion":"#);
        crate::payload::sse::push_json_str(&mut self.frame_suffix, &self.options.logical_model);
        self.frame_suffix.extend_from_slice(br#","responseId":"#);
        crate::payload::sse::push_json_str(&mut self.frame_suffix, &self.id);
        self.frame_suffix.extend_from_slice(b"}\n\n");
    }

    async fn try_fast_text_delta(&mut self, node_index: u32, text: &str) -> AppResult<bool> {
        if self.options.wire.sse_max_frame_length.is_some()
            || self.frame_suffix.is_empty()
            || text.is_empty()
            || self.queue.contains(&node_index)
            || crate::payload::has_large_text(text)
        {
            return Ok(false);
        }
        let Some(slot) = self.nodes.get_mut(&node_index).filter(|slot| !slot.done) else {
            return Ok(false);
        };
        let Some(pos) = slot.position else {
            return Ok(false);
        };
        let Some(crate::urp::Node::Text {
            content, citations, ..
        }) = slot.partial.as_mut()
        else {
            return Ok(false);
        };
        if citations.len() != self.wire.live_citations(pos) {
            return Ok(false);
        }
        if !self.wire.try_append_plain_text(pos, text) {
            return Ok(false);
        }
        content.push_str(text);
        if crate::request_capture::current_sse_capture().is_none() && self.tx.is_closed() {
            return Ok(true);
        }
        const PREFIX: &[u8] = br#"data: {"candidates":[{"content":{"parts":[{"text":"#;
        let mut buf = Vec::with_capacity(PREFIX.len() + text.len() + 16 + self.frame_suffix.len());
        buf.extend_from_slice(PREFIX);
        crate::payload::sse::push_json_str(&mut buf, text);
        buf.extend_from_slice(&self.frame_suffix);
        crate::payload::sse::send_wire_bytes(&self.tx, buf.into()).await;
        Ok(true)
    }

    /// The data frames of one event.
    fn apply(&mut self, mut event: UrpStreamEvent) -> Result<Vec<Value>, String> {
        // Frame-local progress must not enter the accumulated node or be replayed on
        // its next delta. Counters come from the typed usage snapshot on this event.
        let progress = match &mut event {
            UrpStreamEvent::NodeDelta {
                usage, extra_body, ..
            }
            | UrpStreamEvent::NodeDone {
                usage, extra_body, ..
            } => extra_body
                .remove(GEMINI_FRAME_KEY)
                .map(|fields| (fields, usage.take())),
            _ => None,
        };
        let mut frames = self.apply_event(event)?;
        if let Some((Value::Object(fields), usage)) = progress
            && let Some(frame) = frames.last_mut()
            && let Some(candidate) = frame
                .pointer_mut("/candidates/0")
                .and_then(Value::as_object_mut)
        {
            for (key, value) in fields {
                if matches!(key.as_str(), "continuationToken" | "finishReason") {
                    candidate.insert(key, value);
                }
            }
            if let Some(usage) = usage {
                frame["usageMetadata"] = encode_usage_metadata(&usage);
            }
        }
        Ok(frames)
    }

    fn apply_event(&mut self, event: UrpStreamEvent) -> Result<Vec<Value>, String> {
        match event {
            UrpStreamEvent::ResponseStart { id, extra_body, .. } => {
                self.id = id;
                self.rebuild_frame_suffix();
                self.prompt_blocked = nodes::reports_prompt_block(&extra_body);
                Ok(Vec::new())
            }
            UrpStreamEvent::NodeStart {
                node_index,
                header,
                extra_body,
            } => {
                self.on_node_start(node_index, header, extra_body)?;
                Ok(Vec::new())
            }
            UrpStreamEvent::NodeDelta {
                node_index,
                delta,
                extra_body,
                ..
            } => self.on_node_delta(node_index, delta, extra_body),
            UrpStreamEvent::NodeDone {
                node_index, node, ..
            } => self.on_node_done(node_index, node),
            UrpStreamEvent::ResponseDone {
                outcome,
                finish_reason,
                usage,
                output,
                extra_body,
            } => {
                let frames =
                    self.on_response_done(outcome, finish_reason, usage, output, extra_body)?;
                self.terminal = true;
                Ok(frames)
            }
            UrpStreamEvent::Error {
                code,
                message,
                detail,
                extra_body,
            } => {
                self.terminal = true;
                let status = error_status(
                    StreamErrorDetails::from_event(code.as_deref(), &detail, &extra_body),
                    false,
                );
                Ok(vec![error_json(status, &message)])
            }
            UrpStreamEvent::ProviderControl {
                protocol,
                event_name,
                mut data,
                ..
            } if protocol == "gemini" && !is_internal_control(&event_name) => {
                remove_untrusted_internal_keys(&mut data);
                Ok(vec![data])
            }
            UrpStreamEvent::ProviderControl { .. } => Ok(Vec::new()),
        }
    }

    /// One frame for each fragment of the selected candidate.
    fn candidate_frames(&self, candidates: Vec<Value>) -> Vec<Value> {
        let frame = |mut candidate: Value| {
            candidate["index"] = json!(0);
            let mut frame = Map::new();
            frame.insert("responseId".into(), json!(self.id));
            frame.insert("modelVersion".into(), json!(self.options.logical_model));
            frame.insert("candidates".into(), Value::Array(vec![candidate]));
            Value::Object(frame)
        };
        candidates.into_iter().map(frame).collect()
    }

    /// SSF-7: under a frame limit, the text of a plain text fragment splits across frames.
    async fn send(&self, frames: Vec<Value>) -> AppResult<()> {
        let limit = self.options.wire.sse_max_frame_length;
        for mut frame in frames {
            match limit.and_then(|_| take_plain_fragment_text(&mut frame)) {
                Some(text) => {
                    let chunks =
                        split_json_value_by_string_patch(frame, &text, patch_fragment_text, limit);
                    let count = chunks.len();
                    for (index, mut chunk) in chunks.into_iter().enumerate() {
                        // A checkpoint commits the whole fragment, not a prefix of it.
                        if index + 1 < count {
                            if let Some(obj) = chunk.as_object_mut() {
                                obj.remove("usageMetadata");
                            }
                            if let Some(candidate) = chunk
                                .pointer_mut("/candidates/0")
                                .and_then(Value::as_object_mut)
                            {
                                candidate.remove("continuationToken");
                                candidate.remove("finishReason");
                            }
                        }
                        send_plain_sse_json(&self.tx, &chunk).await?;
                    }
                }
                None => send_plain_sse_json(&self.tx, &frame).await?,
            }
        }
        Ok(())
    }

    /// Ends the stream with one native error frame.
    async fn fail(&mut self, message: String) -> AppResult<()> {
        self.terminal = true;
        send_plain_sse_json(&self.tx, &error_json(StatusCode::BAD_GATEWAY, &message)).await?;
        Err(
            AppError::new(StatusCode::BAD_GATEWAY, "stream_encode_failed", message)
                .with_downstream_stream_terminal_sent(!self.tx.is_closed()),
        )
    }
}

impl StreamEncoder for GeminiStreamEncoder {
    fn signature_projection() -> Option<SignatureProjection> {
        // Gemini carries call signatures natively.
        None
    }

    async fn begin_replay(&mut self, response: &UrpResponse) -> AppResult<()> {
        // A replay knows the whole response: an unencodable one fails before any Part, and a
        // failed one replays as its native error body alone, as its non-stream body does.
        match encode_response_checked(response, &self.options.logical_model) {
            Err(message) => self.fail(message).await,
            Ok(body) if body.get("error").is_some() => {
                self.terminal = true;
                send_plain_sse_json(&self.tx, &body).await
            }
            Ok(_) => Ok(()),
        }
    }

    async fn on_event(&mut self, event: UrpStreamEvent) -> AppResult<()> {
        if self.terminal {
            return Ok(());
        }
        if let UrpStreamEvent::NodeStart { extra_body, .. }
        | UrpStreamEvent::NodeDelta { extra_body, .. }
        | UrpStreamEvent::NodeDone { extra_body, .. } = &event
        {
            self.native_terminal |=
                extra_body.get(GEMINI_FRAME_KEY).and_then(Value::as_str) == Some("terminal");
            // Only a terminal frame is reconciled directly from the typed snapshot. All
            // preceding increments stream immediately; there is no one-frame lookahead.
            if self.native_terminal {
                return Ok(());
            }
        }
        if let UrpStreamEvent::NodeDelta {
            node_index,
            delta:
                crate::urp::NodeDelta::Text {
                    ref content,
                    ref citations,
                    logprobs: None,
                    signature: None,
                },
            ref extra_body,
            ..
        } = event
            && citations.is_empty()
            && extra_body.is_empty()
            && self.try_fast_text_delta(node_index, content).await?
        {
            return Ok(());
        }
        match self.apply(event) {
            Ok(frames) => self.send(frames).await,
            Err(message) => self.fail(message).await,
        }
    }

    async fn finish(&mut self) -> AppResult<()> {
        // GEM-10: completion requires a canonical terminal event.
        if self.terminal {
            return Ok(());
        }
        self.fail("Gemini stream has no canonical terminal event".into())
            .await
    }
}

/// Takes the text out of a content frame whose Content has no native members and whose only
/// Part is a plain text fragment. Clients merge consecutive such fragments of one kind into one
/// Part (`wire::plain_fragment_kind`), so only this text can split without changing the Parts
/// a client assembles.
fn take_plain_fragment_text(frame: &mut Value) -> Option<String> {
    let content = frame
        .pointer_mut("/candidates/0/content")?
        .as_object_mut()?;
    if content.keys().any(|key| key != "role" && key != "parts") {
        return None;
    }
    let [part] = content.get_mut("parts")?.as_array_mut()?.as_mut_slice() else {
        return None;
    };
    wire::plain_fragment_kind(part)?;
    match part["text"].take() {
        Value::String(text) => Some(text),
        _ => None,
    }
}

fn patch_fragment_text(frame: &mut Value, text: &str) {
    frame["candidates"][0]["content"]["parts"][0]["text"] = json!(text);
}
