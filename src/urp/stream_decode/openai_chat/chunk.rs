//! One upstream SSE event: the chunk envelope, the terminal state of the choice, and the
//! dispatch of each delta member in a fixed order.

use super::content::{content_blocks, validate_content_media};
use super::state::{ChatStreamState, Flow};
use super::tool_calls::{CallSurface, legacy_function_call_as_tool_call};
use crate::error::AppResult;
use crate::handlers::usage::{
    StreamChunkMetrics, parse_usage_from_chat_object, record_stream_chunk_metrics,
    record_stream_terminal_event, response_inference_geo, response_service_tier,
};
use crate::urp::capabilities::MappedChatReasoning;
use crate::urp::{
    CHAT_CHOICE_EXTRA_BODY_KEY, CHAT_NATIVE_FINISH_REASON_EXTRA_KEY, FinishReason,
    ProviderProtocol, UrpStreamEvent, is_internal_key,
};
use serde_json::{Map, Value};
use std::collections::HashMap;

static NULL_DELTA: Value = Value::Null;

impl ChatStreamState<'_> {
    pub(super) async fn on_sse_event(
        &mut self,
        event: crate::payload::sse::Frame,
    ) -> AppResult<Flow> {
        let ttfb_ms = self
            .started_at
            .take()
            .map(|started_at| started_at.elapsed().as_millis() as u64);
        if event.data.is_done() {
            record_stream_chunk_metrics(
                &self.runtime_metrics,
                StreamChunkMetrics {
                    ttfb_ms,
                    done_sentinel: true,
                    visible_output_bytes: std::mem::take(&mut self.pending_visible_output_bytes),
                    ..StreamChunkMetrics::default()
                },
            )
            .await;
            if !self.terminal_seen {
                self.terminal_error(
                    "upstream_stream_missing_terminal",
                    "upstream Chat Completions stream sent [DONE] before a terminal finish_reason",
                    None,
                    None,
                )
                .await?;
                return Ok(Flow::Stop);
            }
            return Ok(Flow::Done);
        }
        let chunk: Value = match event.data.into_json() {
            Ok(chunk) => chunk,
            Err((error, raw_data)) => {
                record_stream_chunk_metrics(
                    &self.runtime_metrics,
                    StreamChunkMetrics {
                        ttfb_ms,
                        ..StreamChunkMetrics::default()
                    },
                )
                .await;
                self.terminal_error(
                    "invalid_upstream_sse_json",
                    &format!("invalid Chat Completions SSE JSON: {error}"),
                    None,
                    Some(Value::String(raw_data)),
                )
                .await?;
                return Ok(Flow::Stop);
            }
        };
        self.on_chunk(&chunk, ttfb_ms).await
    }

    async fn on_chunk(&mut self, chunk: &Value, ttfb_ms: Option<u64>) -> AppResult<Flow> {
        if !self.response_started
            && let Some(id) = chunk.get("id").and_then(Value::as_str)
        {
            self.response_id = id.to_string();
        }
        let usage = parse_usage_from_chat_object(chunk);
        if usage.is_some() {
            self.latest_usage.clone_from(&usage);
        }
        record_stream_chunk_metrics(
            &self.runtime_metrics,
            StreamChunkMetrics {
                ttfb_ms,
                done_sentinel: false,
                response_service_tier: response_service_tier(chunk),
                response_inference_geo: response_inference_geo(chunk),
                response_model: chunk.get("model").and_then(Value::as_str),
                usage,
                visible_output_bytes: std::mem::take(&mut self.pending_visible_output_bytes),
            },
        )
        .await;

        let choice = chunk
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|choices| choices.first())
            .and_then(Value::as_object);
        if let Some(error) = chunk_error(chunk, choice) {
            self.terminal_error(
                "upstream_chat_error",
                "upstream Chat Completions error",
                Some(chunk.clone()),
                Some(error.clone()),
            )
            .await?;
            return Ok(Flow::Stop);
        }
        if let Some(choice) = choice
            && let Some(reason) = choice
                .get("finish_reason")
                .and_then(Value::as_str)
                .filter(|reason| !reason.is_empty())
        {
            if reason == "error" {
                self.terminal_error(
                    "upstream_chat_error",
                    "upstream Chat Completions stream terminated with finish_reason=error",
                    Some(chunk.clone()),
                    None,
                )
                .await?;
                return Ok(Flow::Stop);
            }
            self.on_finish_reason(choice, reason).await;
        }

        let delta = choice
            .and_then(|choice| choice.get("delta"))
            .unwrap_or(&NULL_DELTA);
        let message = choice.and_then(|choice| choice.get("message"));
        for content in [
            delta.get("content"),
            delta.get("images"),
            message.and_then(|message| message.get("images")),
            message.and_then(|message| message.get("content")),
        ]
        .into_iter()
        .flatten()
        {
            if let Err(message) = validate_content_media(content) {
                self.terminal_error("malformed_media", &message, None, None)
                    .await?;
                return Ok(Flow::Stop);
            }
        }
        let mapped = self
            .wire_paths
            .as_ref()
            .zip(delta.as_object())
            .map_or_else(MappedChatReasoning::default, |(paths, delta)| {
                paths.read_reasoning(delta)
            });
        self.begin_delta(chunk, choice, delta, !mapped.is_empty())
            .await?;
        self.on_delta(choice, delta, mapped).await?;
        // Delta members that no typed delta carried still reach a Chat downstream in their own
        // frame. Choice members and null placeholders alone wait for the next typed delta.
        if self
            .delta_extra
            .iter()
            .any(|(key, value)| key != CHAT_CHOICE_EXTRA_BODY_KEY && !value.is_null())
        {
            self.start_response(HashMap::new()).await?;
            let mut members = std::mem::take(&mut self.delta_extra);
            let mut extra_body = HashMap::new();
            if let Some(choice) = members.remove(CHAT_CHOICE_EXTRA_BODY_KEY) {
                extra_body.insert(CHAT_CHOICE_EXTRA_BODY_KEY.to_owned(), choice);
            }
            self.send(UrpStreamEvent::ProviderControl {
                protocol: ProviderProtocol::ChatCompletion.as_str().to_owned(),
                event_name: "delta".to_owned(),
                data: Value::Object(members),
                extra_body,
            })
            .await?;
        }
        if let Some(message) = message.and_then(Value::as_object) {
            self.on_terminal_message(message).await?;
        }
        Ok(Flow::Continue)
    }

    /// Records a terminal `finish_reason` other than `error`.
    async fn on_finish_reason(&mut self, choice: &Map<String, Value>, reason: &str) {
        self.terminal_seen = true;
        let finish_reason = parse_finish_reason(reason);
        self.finish_reason = Some(finish_reason);
        if finish_reason == FinishReason::Other {
            self.terminal_extra.insert(
                CHAT_NATIVE_FINISH_REASON_EXTRA_KEY.to_string(),
                Value::String(reason.to_string()),
            );
        }
        let choice_extra = chat_choice_extra(choice);
        if !choice_extra.is_empty() {
            self.terminal_extra.insert(
                CHAT_CHOICE_EXTRA_BODY_KEY.to_string(),
                Value::Object(choice_extra),
            );
        }
        record_stream_terminal_event(&self.runtime_metrics, "chat.completion.chunk", Some(reason))
            .await;
    }

    /// Records the members no typed field owns and starts the response when the chunk opens it.
    async fn begin_delta(
        &mut self,
        chunk: &Value,
        choice: Option<&Map<String, Value>>,
        delta: &Value,
        has_mapped_reasoning: bool,
    ) -> AppResult<()> {
        if let Some(delta) = delta.as_object() {
            self.extend_delta_extra(delta, KNOWN_DELTA_MEMBERS);
        }
        // The choice members of the terminal chunk belong to `ResponseDone` instead.
        if !self.terminal_seen
            && let Some(choice) = choice
        {
            let choice_extra = chat_choice_extra(choice);
            if !choice_extra.is_empty() {
                self.delta_extra.insert(
                    CHAT_CHOICE_EXTRA_BODY_KEY.to_string(),
                    Value::Object(choice_extra),
                );
            }
        }
        if self.phase.is_none() {
            self.phase = delta
                .get("phase")
                .and_then(Value::as_str)
                .map(str::to_string);
        }
        if !self.response_started {
            if self.created_at.is_none() {
                self.created_at = chunk.get("created").and_then(Value::as_i64);
            }
            if self.chunk_extra.is_none() {
                let chunk_extra = chunk
                    .as_object()
                    .map(|chunk| unknown_members(chunk, KNOWN_CHUNK_MEMBERS))
                    .unwrap_or_default();
                if !chunk_extra.is_empty() {
                    self.chunk_extra = Some(chunk_extra);
                }
            }
        }
        let has_payload = has_mapped_reasoning || self.delta_has_payload(delta);
        if delta.get("role").and_then(Value::as_str) == Some("assistant") {
            // A role-only first delta carries its unknown members on `ResponseStart`.
            let start_extra =
                if !self.response_started && !has_payload && !self.delta_extra.is_empty() {
                    self.take_delta_extra()
                } else {
                    HashMap::new()
                };
            self.start_response(start_extra).await?;
        } else if has_payload || choice.is_some_and(|choice| choice.contains_key("message")) {
            self.start_response(HashMap::new()).await?;
        }
        Ok(())
    }

    async fn on_delta(
        &mut self,
        choice: Option<&Map<String, Value>>,
        delta: &Value,
        mapped: MappedChatReasoning<'_>,
    ) -> AppResult<()> {
        let content_text = delta
            .get("content")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty());
        let has_tool_calls = delta
            .get("tool_calls")
            .and_then(Value::as_array)
            .is_some_and(|calls| !calls.is_empty())
            || delta
                .get("function_call")
                .is_some_and(|call| !call.is_null());
        // A final signature can share the frame that starts visible output. Apply it before
        // closing the thinking block rather than creating a second reasoning node after text.
        self.on_reasoning_delta(delta, mapped).await?;
        // PC8: an empty first `content` must not open a text node ahead of reasoning.
        if let Some(text) = content_text {
            let logprobs = choice_logprobs(choice, "content");
            self.push_text(text, logprobs).await?;
        }
        if let Some(annotations) = delta.get("annotations").and_then(Value::as_array) {
            self.on_annotations(annotations).await?;
        }
        if let Some(refusal) = delta.get("refusal").and_then(Value::as_str) {
            let logprobs = choice_logprobs(choice, "refusal");
            self.push_refusal(refusal, logprobs).await?;
        }
        if let Some(audio) = delta.get("audio").and_then(Value::as_object) {
            self.on_audio(audio, false).await?;
        }
        if let Some(blocks) = delta.get("content").and_then(content_blocks) {
            self.on_content_blocks(blocks).await?;
        }
        if let Some(images) = delta.get("images").and_then(Value::as_array) {
            for image in images.iter().filter_map(Value::as_object) {
                self.start_media_item(image, true).await?;
            }
            self.streamed_images += images.len();
        }
        if has_tool_calls {
            self.close_reasoning().await?;
            self.close_refusal().await?;
            self.close_text().await?;
        }
        if let Some(tool_calls) = delta.get("tool_calls").and_then(Value::as_array) {
            for (position, tool_call) in tool_calls.iter().enumerate() {
                self.on_tool_call_delta(tool_call, position, CallSurface::ToolCalls)
                    .await?;
            }
        }
        if let Some(function_call) = delta
            .get("function_call")
            .and_then(legacy_function_call_as_tool_call)
        {
            self.on_tool_call_delta(&function_call, 0, CallSurface::Legacy)
                .await?;
        }
        Ok(())
    }

    /// Whether `delta` carries output, so its chunk opens the response without `role`.
    fn delta_has_payload(&self, delta: &Value) -> bool {
        delta.get("images").is_some_and(Value::is_array)
            || delta.get("content").is_some_and(|value| !value.is_null())
            || delta
                .get("audio")
                .and_then(Value::as_object)
                .is_some_and(|audio| !audio.is_empty())
            || (self.allows_builtin_reasoning("reasoning_details")
                && delta
                    .get("reasoning_details")
                    .and_then(Value::as_array)
                    .is_some_and(|details| !details.is_empty()))
            || [
                "reasoning",
                "reasoning_content",
                "reasoning_opaque",
                "refusal",
            ]
            .iter()
            .any(|field| {
                (*field == "refusal" || self.allows_builtin_reasoning(field))
                    && delta
                        .get(*field)
                        .and_then(Value::as_str)
                        .is_some_and(|value| !value.is_empty())
            })
            || delta
                .get("tool_calls")
                .and_then(Value::as_array)
                .is_some_and(|calls| !calls.is_empty())
            || delta
                .get("function_call")
                .and_then(Value::as_object)
                .is_some_and(|call| !call.is_empty())
    }
    pub(super) fn extend_delta_extra(&mut self, object: &Map<String, Value>, known: &[&str]) {
        match &self.wire_paths {
            Some(paths) => self.delta_extra.extend(paths.message_extras(object, known)),
            None => self.delta_extra.extend(
                object
                    .iter()
                    .filter(|(key, _)| !is_internal_key(key) && !known.contains(&key.as_str()))
                    .map(|(key, value)| (key.clone(), value.clone())),
            ),
        }
    }
}

const KNOWN_CHUNK_MEMBERS: &[&str] = &[
    "id", "object", "created", "model", "choices", "usage", "error",
    // OpenRouter's upstream identity is not a response member (DC6a).
    "provider",
];
const KNOWN_CHOICE_MEMBERS: &[&str] = &["index", "delta", "message", "finish_reason", "logprobs"];
const KNOWN_DELTA_MEMBERS: &[&str] = &[
    "role",
    "content",
    "images",
    "reasoning",
    "reasoning_content",
    "reasoning_details",
    "reasoning_opaque",
    "tool_calls",
    "function_call",
    "refusal",
    "audio",
    "annotations",
    "phase",
];

/// The members of `object` outside `known`, without internal keys.
fn unknown_members(object: &Map<String, Value>, known: &[&str]) -> Map<String, Value> {
    object
        .iter()
        .filter(|(key, _)| !is_internal_key(key) && !known.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

fn chat_choice_extra(choice: &Map<String, Value>) -> Map<String, Value> {
    unknown_members(choice, KNOWN_CHOICE_MEMBERS)
}

/// A native error object of the chunk or of its choice.
fn chunk_error<'v>(chunk: &'v Value, choice: Option<&'v Map<String, Value>>) -> Option<&'v Value> {
    chunk
        .get("error")
        .filter(|error| !error.is_null())
        .or_else(|| {
            choice
                .and_then(|choice| choice.get("error"))
                .filter(|error| !error.is_null())
        })
}

fn choice_logprobs(
    choice: Option<&Map<String, Value>>,
    field: &str,
) -> Option<Vec<crate::urp::TokenLogprob>> {
    crate::urp::logprobs::decode(
        choice
            .and_then(|choice| choice.get("logprobs"))
            .and_then(|logprobs| logprobs.get(field)),
    )
}

fn parse_finish_reason(reason: &str) -> FinishReason {
    match reason {
        "stop" => FinishReason::Stop,
        "length" => FinishReason::Length,
        "tool_calls" | "function_call" => FinishReason::ToolCalls,
        "content_filter" => FinishReason::ContentFilter,
        _ => FinishReason::Other,
    }
}
