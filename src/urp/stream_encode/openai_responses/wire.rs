//! Numbered Responses SSE emission (STR1, STR2, STR3a).

use crate::error::{AppError, AppResult};
use crate::payload::sse::WireEvent as Event;
use crate::urp::decode::remove_untrusted_internal_keys;
use crate::urp::stream_helpers::{
    normalize_responses_payload, send_named_sse_json, send_plain_sse_json,
    send_responses_delta_string, send_responses_event, split_wrapped_responses_json_string_field,
};
use crate::urp::{RESPONSES_EVENT_FIELDS_EXTRA_KEY, TokenLogprob, UrpStreamEvent};
use axum::http::StatusCode;
use bytes::BytesMut;
use serde_json::{Value, json};
use std::collections::HashMap;
use tokio::sync::mpsc;

const WIRE_SLAB_BYTES: usize = 1024;

pub(super) struct Wire {
    tx: mpsc::Sender<Event>,
    seq: u64,
    codex: bool,
    max_frame_length: Option<usize>,
    scratch: BytesMut,
    /// Fields for the current URP event only, keyed by native frame type.
    pub(super) native_fields: Value,
}

impl Wire {
    pub(super) fn new(
        tx: mpsc::Sender<Event>,
        max_frame_length: Option<usize>,
        codex: bool,
    ) -> Self {
        Self {
            tx,
            seq: 0,
            codex,
            max_frame_length,
            scratch: BytesMut::new(),
            native_fields: Value::Null,
        }
    }

    pub(super) fn begin_event(&mut self, event: &mut UrpStreamEvent) {
        let (UrpStreamEvent::ResponseStart { extra_body, .. }
        | UrpStreamEvent::NodeStart { extra_body, .. }
        | UrpStreamEvent::NodeDelta { extra_body, .. }
        | UrpStreamEvent::NodeDone { extra_body, .. }
        | UrpStreamEvent::ResponseDone { extra_body, .. }
        | UrpStreamEvent::ProviderControl { extra_body, .. }
        | UrpStreamEvent::Error { extra_body, .. }) = event;
        self.native_fields = extra_body
            .remove(RESPONSES_EVENT_FIELDS_EXTRA_KEY)
            .unwrap_or_default();
    }

    pub(super) fn agent(&self, name: &str) -> Option<&Value> {
        self.native_fields.get(name)?.get("agent")
    }

    /// The native text part that opens the current node had no `logprobs` member.
    pub(super) fn part_without_logprobs(&self) -> bool {
        self.native_fields
            .get("response.content_part.added")
            .and_then(|fields| fields.get("logprobs"))
            == Some(&Value::Bool(false))
    }

    pub(super) fn attribute(&mut self, name: &str, payload: &mut Value) {
        let Some(fields) = self
            .native_fields
            .get_mut(name)
            .and_then(Value::as_object_mut)
        else {
            return;
        };
        let agent = fields.remove("agent").or_else(|| {
            let parts = fields.get_mut("parts")?.as_object_mut()?;
            parts.remove(&payload.get("content_index")?.as_u64()?.to_string())
        });
        if let Some(mut agent) = agent {
            remove_untrusted_internal_keys(&mut agent);
            payload["agent"] = agent;
        }
    }

    #[inline]
    fn ensure_scratch(&mut self, needed: usize) {
        if self.scratch.capacity() < needed {
            self.scratch = BytesMut::with_capacity(needed.max(WIRE_SLAB_BYTES));
        }
    }

    pub(super) fn max_frame_length(&self) -> Option<usize> {
        self.max_frame_length
    }

    fn omit_sequence(&self, name: &str) -> bool {
        self.codex
            && self
                .native_fields
                .get(name)
                .and_then(|v| v.get("sequence_number"))
                == Some(&Value::Bool(false))
    }

    // Codex carries the event name in the JSON type alone. Even a delta with
    // an excluded sequence_number occupies its position in the stream.
    async fn numbered(&mut self, name: &str, data: Value) -> AppResult<()> {
        if !self.codex {
            return send_responses_event(&self.tx, &mut self.seq, name, data).await;
        }
        let mut payload = normalize_responses_payload(self.seq, name, data);
        self.seq += 1;
        if self.omit_sequence(name) {
            payload
                .as_object_mut()
                .expect("normalized event")
                .remove("sequence_number");
        }
        send_plain_sse_json(&self.tx, &payload).await
    }

    pub(super) async fn event(&mut self, name: &str, mut data: Value) -> AppResult<()> {
        self.attribute(name, &mut data);
        self.numbered(name, data).await
    }

    /// Sends `content` as the `delta` member of `template`, split across frames under the
    /// frame limit.
    pub(super) async fn delta(
        &mut self,
        name: &str,
        mut template: Value,
        content: &str,
    ) -> AppResult<()> {
        self.attribute(name, &mut template);
        if self.codex {
            for part in split_wrapped_responses_json_string_field(
                self.seq,
                name,
                template,
                "delta",
                content,
                self.max_frame_length,
            ) {
                self.numbered(name, part).await?;
            }
            return Ok(());
        }
        send_responses_delta_string(
            &self.tx,
            &mut self.seq,
            name,
            template,
            "delta",
            content,
            self.max_frame_length,
        )
        .await
    }

    /// Zero-`Value` fast path for `response.output_text.delta` without logprobs or frame limit.
    pub(super) async fn try_fast_text_delta(
        &mut self,
        item_id: &str,
        output_index: usize,
        content_index: u32,
        text: &str,
        phase: Option<&str>,
        obfuscation: Option<&str>,
    ) -> AppResult<bool> {
        if self.max_frame_length.is_some()
            || self.agent("response.output_text.delta").is_some()
            || crate::payload::has_large_text(text)
        {
            return Ok(false);
        }
        let seq = self.seq;
        self.seq += 1;
        if crate::request_capture::current_sse_capture().is_none() && self.tx.is_closed() {
            return Ok(true);
        }
        use std::fmt::Write as _;
        let needed = 180
            + item_id.len()
            + text.len()
            + phase.map_or(0, |s| s.len() + 12)
            + obfuscation.map_or(0, |s| s.len() + 18);
        self.ensure_scratch(needed);
        if !self.codex {
            self.scratch
                .extend_from_slice(b"event: response.output_text.delta\n");
        }
        let _ = write!(
            &mut self.scratch,
            "data: {{\"content_index\":{content_index},\"delta\":"
        );
        crate::payload::sse::push_json_str_bytes(&mut self.scratch, text);
        self.scratch.extend_from_slice(br#","item_id":"#);
        crate::payload::sse::push_json_str_bytes(&mut self.scratch, item_id);
        self.scratch.extend_from_slice(br#","logprobs":[]"#);
        if let Some(obfuscation) = obfuscation {
            self.scratch.extend_from_slice(br#","obfuscation":"#);
            crate::payload::sse::push_json_str_bytes(&mut self.scratch, obfuscation);
        }
        let _ = write!(&mut self.scratch, ",\"output_index\":{output_index}");
        if let Some(phase) = phase {
            self.scratch.extend_from_slice(br#","phase":"#);
            crate::payload::sse::push_json_str_bytes(&mut self.scratch, phase);
        }
        if !self.omit_sequence("response.output_text.delta") {
            let _ = write!(&mut self.scratch, ",\"sequence_number\":{seq}");
        }
        self.scratch
            .extend_from_slice(b",\"type\":\"response.output_text.delta\"}\n\n");
        let frame = self.scratch.split().freeze();
        crate::payload::sse::send_wire_bytes(&self.tx, frame).await;
        Ok(true)
    }

    /// Zero-`Value` fast path for tool call argument/input delta events.
    pub(super) async fn try_fast_arguments_delta(
        &mut self,
        event_name: &str,
        item_id: &str,
        output_index: usize,
        arguments: &str,
        obfuscation: Option<&str>,
    ) -> AppResult<bool> {
        if self.max_frame_length.is_some()
            || self.agent(event_name).is_some()
            || crate::payload::has_large_text(arguments)
        {
            return Ok(false);
        }
        let seq = self.seq;
        self.seq += 1;
        if crate::request_capture::current_sse_capture().is_none() && self.tx.is_closed() {
            return Ok(true);
        }
        use std::fmt::Write as _;
        let needed = 128
            + event_name.len() * 2
            + item_id.len()
            + arguments.len()
            + obfuscation.map_or(0, |s| s.len() + 18);
        self.ensure_scratch(needed);
        if !self.codex {
            let _ = writeln!(&mut self.scratch, "event: {event_name}");
        }
        self.scratch.extend_from_slice(b"data: {\"delta\":");
        crate::payload::sse::push_json_str_bytes(&mut self.scratch, arguments);
        self.scratch.extend_from_slice(br#","item_id":"#);
        crate::payload::sse::push_json_str_bytes(&mut self.scratch, item_id);
        if let Some(obfuscation) = obfuscation {
            self.scratch.extend_from_slice(br#","obfuscation":"#);
            crate::payload::sse::push_json_str_bytes(&mut self.scratch, obfuscation);
        }
        let _ = write!(&mut self.scratch, ",\"output_index\":{output_index}");
        if !self.omit_sequence(event_name) {
            let _ = write!(&mut self.scratch, ",\"sequence_number\":{seq}");
        }
        self.scratch.extend_from_slice(b",\"type\":");
        crate::payload::sse::push_json_str_bytes(&mut self.scratch, event_name);
        self.scratch.extend_from_slice(b"}\n\n");
        let frame = self.scratch.split().freeze();
        crate::payload::sse::send_wire_bytes(&self.tx, frame).await;
        Ok(true)
    }

    /// `response.output_text.delta` with token scores; a split frame never repeats a token.
    pub(super) async fn text_delta(
        &mut self,
        mut payload: Value,
        text: &str,
        scores: Option<&[TokenLogprob]>,
    ) -> AppResult<()> {
        const NAME: &str = "response.output_text.delta";
        let Some(scores) = scores else {
            payload["logprobs"] = json!([]);
            return self.delta(NAME, payload, text).await;
        };
        payload["delta"] = json!(text);
        payload["logprobs"] = crate::urp::logprobs::encode_openai(scores);
        self.attribute(NAME, &mut payload);
        if self
            .max_frame_length
            .is_some_and(|limit| payload.to_string().len() + 80 > limit)
        {
            for (text, scores) in crate::urp::logprobs::fragments(scores) {
                let mut part = payload.clone();
                part["delta"] = json!(text);
                part["logprobs"] = crate::urp::logprobs::encode_openai(&scores);
                self.numbered(NAME, part).await?;
            }
            Ok(())
        } else {
            self.numbered(NAME, payload).await
        }
    }

    /// STR3q: a provider-control event keeps exactly its upstream fields; only an existing
    /// `sequence_number` is renumbered.
    pub(super) async fn passthrough(&mut self, name: &str, mut data: Value) -> AppResult<()> {
        if let Some(obj) = data.as_object_mut() {
            obj.entry("type".to_string()).or_insert_with(|| json!(name));
            if let Some(number) = obj.get_mut("sequence_number") {
                *number = json!(self.seq);
                self.seq += 1;
            }
        }
        if self.codex {
            send_plain_sse_json(&self.tx, &data).await
        } else {
            send_named_sse_json(&self.tx, name, data).await
        }
    }

    /// Ends the stream with the native `unsupported_media` error. Always returns `Err`,
    /// marked as terminal-sent when the frame reached an open receiver (FP6j).
    pub(super) async fn media_error(&mut self, message: &str) -> AppResult<()> {
        self.event(
            "error",
            json!({ "code": "unsupported_media", "message": message, "param": null }),
        )
        .await?;
        Err(
            AppError::new(StatusCode::BAD_GATEWAY, "unsupported_media", message)
                .with_downstream_stream_terminal_sent(!self.tx.is_closed()),
        )
    }
}

/// STR3g: copies an upstream `obfuscation` member onto a delta payload.
pub(super) fn with_delta_wire_fields(
    mut payload: Value,
    event_extra: &HashMap<String, Value>,
) -> Value {
    if let Some(obfuscation) = event_extra.get("obfuscation") {
        payload["obfuscation"] = obfuscation.clone();
    }
    payload
}
