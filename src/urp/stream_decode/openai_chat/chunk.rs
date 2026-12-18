//! One upstream SSE event: the chunk envelope, the terminal state of the choice, and the
//! dispatch of each delta member in a fixed order.

use super::content::{content_blocks, validate_content_media};
use super::state::{ChatStreamState, Flow};
use super::tool_calls::{CallSurface, legacy_function_call_as_tool_call};
use crate::error::AppResult;
use crate::urp::capabilities::MappedChatReasoning;
use crate::urp::stream_metrics::{
    StreamChunkMetrics, record_stream_chunk_metrics, record_stream_terminal_event,
    response_inference_geo, response_service_tier,
};
use crate::urp::usage::parse_usage_from_chat_object;
use crate::urp::{
    CHAT_CHOICE_EXTRA_BODY_KEY, CHAT_NATIVE_FINISH_REASON_EXTRA_KEY,
    CHAT_OMITTED_CONTENT_EXTRA_KEY, FinishReason, ProviderProtocol, UrpStreamEvent,
    is_internal_key,
};
use serde::de::{self, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;

static NULL_DELTA: Value = Value::Null;

struct FastChatTextDelta<'a> {
    content: Cow<'a, str>,
    model: Option<Cow<'a, str>>,
}

struct StrictNull;
impl<'de> de::Deserialize<'de> for StrictNull {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = StrictNull;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("null")
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(StrictNull)
            }
        }
        d.deserialize_unit(V)
    }
}

struct NullOrEmptyStr;
impl<'de> de::Deserialize<'de> for NullOrEmptyStr {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = NullOrEmptyStr;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("null or empty string")
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(NullOrEmptyStr)
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                if v.is_empty() {
                    Ok(NullOrEmptyStr)
                } else {
                    Err(E::custom("non-empty"))
                }
            }
        }
        d.deserialize_any(V)
    }
}

struct NullOrAssistantRole;
impl<'de> de::Deserialize<'de> for NullOrAssistantRole {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = NullOrAssistantRole;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("null or assistant")
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(NullOrAssistantRole)
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                if v == "assistant" {
                    Ok(NullOrAssistantRole)
                } else {
                    Err(E::custom("non-assistant role"))
                }
            }
        }
        d.deserialize_any(V)
    }
}

use super::super::CowStr;

struct OptCowStr<'a>(Option<Cow<'a, str>>);
impl<'de: 'a, 'a> de::Deserialize<'de> for OptCowStr<'a> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = OptCowStr<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("optional string")
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(OptCowStr(None))
            }
            fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(OptCowStr(None))
            }
            fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
                <CowStr<'de> as de::Deserialize<'de>>::deserialize(d).map(|c| OptCowStr(Some(c.0)))
            }
            fn visit_borrowed_str<E: de::Error>(self, v: &'de str) -> Result<Self::Value, E> {
                Ok(OptCowStr(Some(Cow::Borrowed(v))))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(OptCowStr(Some(Cow::Owned(v.to_owned()))))
            }
            fn visit_string<E: de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(OptCowStr(Some(Cow::Owned(v))))
            }
        }
        d.deserialize_option(V)
    }
}

struct FastDeltaObj<'a>(Cow<'a, str>);
impl<'de: 'a, 'a> de::Deserialize<'de> for FastDeltaObj<'a> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = FastDeltaObj<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("chat delta object")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut content: Option<Cow<'de, str>> = None;
                while let Some(key) = map.next_key::<&'de str>()? {
                    match key {
                        "content" => {
                            let s = map.next_value::<CowStr<'de>>()?.0;
                            if s.is_empty() {
                                return Err(de::Error::custom("empty content"));
                            }
                            content = Some(s);
                        }
                        "role" => {
                            let _ = map.next_value::<NullOrAssistantRole>()?;
                        }
                        "refusal" | "reasoning" | "reasoning_content" => {
                            let _ = map.next_value::<NullOrEmptyStr>()?;
                        }
                        _ => return Err(de::Error::custom("fallback")),
                    }
                }
                match content {
                    Some(c) => Ok(FastDeltaObj(c)),
                    None => Err(de::Error::custom("missing content")),
                }
            }
        }
        d.deserialize_map(V)
    }
}

struct FastChoiceObj<'a>(Cow<'a, str>);
impl<'de: 'a, 'a> de::Deserialize<'de> for FastChoiceObj<'a> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = FastChoiceObj<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("chat choice object")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut content: Option<Cow<'de, str>> = None;
                while let Some(key) = map.next_key::<&'de str>()? {
                    match key {
                        "index" => {
                            let _ = map.next_value::<IgnoredAny>()?;
                        }
                        "delta" => {
                            content = Some(map.next_value::<FastDeltaObj<'de>>()?.0);
                        }
                        "finish_reason" => {
                            let _ = map.next_value::<NullOrEmptyStr>()?;
                        }
                        "logprobs" => {
                            let _ = map.next_value::<StrictNull>()?;
                        }
                        _ => return Err(de::Error::custom("fallback")),
                    }
                }
                match content {
                    Some(c) => Ok(FastChoiceObj(c)),
                    None => Err(de::Error::custom("missing delta")),
                }
            }
        }
        d.deserialize_map(V)
    }
}

struct FastChoicesSeq<'a>(Cow<'a, str>);
impl<'de: 'a, 'a> de::Deserialize<'de> for FastChoicesSeq<'a> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = FastChoicesSeq<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("single-element choices array")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let Some(first) = seq.next_element::<FastChoiceObj<'de>>()? else {
                    return Err(de::Error::custom("empty choices"));
                };
                if seq.next_element::<IgnoredAny>()?.is_some() {
                    return Err(de::Error::custom("multiple choices"));
                }
                Ok(FastChoicesSeq(first.0))
            }
        }
        d.deserialize_seq(V)
    }
}

impl<'de: 'a, 'a> de::Deserialize<'de> for FastChatTextDelta<'a> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = FastChatTextDelta<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("chat completion text delta chunk")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut content: Option<Cow<'de, str>> = None;
                let mut model: Option<Cow<'de, str>> = None;
                while let Some(key) = map.next_key::<&'de str>()? {
                    match key {
                        "id" | "object" | "created" | "provider" => {
                            let _ = map.next_value::<IgnoredAny>()?;
                        }
                        "model" => {
                            model = map.next_value::<OptCowStr<'de>>()?.0;
                        }
                        "usage" | "error" => {
                            let _ = map.next_value::<StrictNull>()?;
                        }
                        "choices" => {
                            content = Some(map.next_value::<FastChoicesSeq<'de>>()?.0);
                        }
                        _ => return Err(de::Error::custom("fallback")),
                    }
                }
                match content {
                    Some(content) => Ok(FastChatTextDelta { content, model }),
                    None => Err(de::Error::custom("missing choices")),
                }
            }
        }
        d.deserialize_map(V)
    }
}

#[inline]
fn fast_parse_chat_text_delta(raw: &[u8]) -> Option<FastChatTextDelta<'_>> {
    serde_json::from_slice::<FastChatTextDelta<'_>>(raw).ok()
}

impl ChatStreamState {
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
        if self.response_started
            && !self.terminal_seen
            && self.wire_paths.is_none()
            && self.delta_extra.is_empty()
            && let Some(raw) = event.data.as_bytes_slice()
            && let Some(fast) = fast_parse_chat_text_delta(raw)
        {
            let model_changed = fast
                .model
                .as_deref()
                .is_some_and(|m| !m.is_empty() && self.recorded_model.as_deref() != Some(m));
            if ttfb_ms.is_some() || model_changed {
                if model_changed {
                    self.recorded_model = fast.model.as_deref().map(str::to_owned);
                }
                record_stream_chunk_metrics(
                    &self.runtime_metrics,
                    StreamChunkMetrics {
                        ttfb_ms,
                        done_sentinel: false,
                        response_service_tier: None,
                        response_inference_geo: None,
                        response_model: fast.model.as_deref(),
                        usage: None,
                        visible_output_bytes: std::mem::take(
                            &mut self.pending_visible_output_bytes,
                        ),
                    },
                )
                .await;
            }
            self.push_text(fast.content.as_ref(), None).await?;
            return Ok(Flow::Continue);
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

    async fn record_chunk_metrics(&mut self, chunk: &Value, ttfb_ms: Option<u64>) {
        let usage = parse_usage_from_chat_object(chunk);
        if usage.is_some() {
            self.latest_usage.clone_from(&usage);
        }
        let service_tier = response_service_tier(chunk);
        let inference_geo = response_inference_geo(chunk);
        let response_model = chunk.get("model").and_then(Value::as_str);
        let model_changed = response_model
            .is_some_and(|m| !m.is_empty() && self.recorded_model.as_deref() != Some(m));
        if !(ttfb_ms.is_some()
            || usage.is_some()
            || service_tier.is_some()
            || inference_geo.is_some()
            || model_changed)
        {
            return;
        }
        if model_changed {
            self.recorded_model = response_model.map(str::to_owned);
        }
        record_stream_chunk_metrics(
            &self.runtime_metrics,
            StreamChunkMetrics {
                ttfb_ms,
                done_sentinel: false,
                response_service_tier: service_tier,
                response_inference_geo: inference_geo,
                response_model,
                usage,
                visible_output_bytes: std::mem::take(&mut self.pending_visible_output_bytes),
            },
        )
        .await;
    }

    /// Delta members that no typed delta carried still reach a Chat downstream in their own
    /// frame. Choice members and null placeholders alone wait for the next typed delta.
    async fn flush_pending_delta_extra(&mut self) -> AppResult<()> {
        if !self
            .delta_extra
            .iter()
            .any(|(key, value)| key != CHAT_CHOICE_EXTRA_BODY_KEY && !value.is_null())
        {
            return Ok(());
        }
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
        .await
    }

    async fn on_chunk(&mut self, chunk: &Value, ttfb_ms: Option<u64>) -> AppResult<Flow> {
        if !self.response_started
            && let Some(id) = chunk.get("id").and_then(Value::as_str)
        {
            self.response_id = id.to_string();
        }
        self.record_chunk_metrics(chunk, ttfb_ms).await;

        let choice = chunk
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|choices| choices.first())
            .and_then(Value::as_object);
        // Moderation is a member of the final choices:[] chunk, not of the common
        // envelope. It can also be the only result after the finish reason.
        if choice.is_none()
            && let Some(moderation) = chunk.get("moderation")
        {
            self.terminal_extra
                .insert("moderation".into(), moderation.clone());
        }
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
        self.flush_pending_delta_extra().await?;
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
            let mut start_extra =
                if !self.response_started && !has_payload && !self.delta_extra.is_empty() {
                    self.take_delta_extra()
                } else {
                    HashMap::new()
                };
            if !self.response_started && !has_payload && delta.get("content").is_none() {
                start_extra.insert(CHAT_OMITTED_CONTENT_EXTRA_KEY.into(), Value::Bool(true));
            }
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
            let tail = choice.filter(|choice| {
                self.terminal_seen && choice.get("finish_reason").is_none_or(Value::is_null)
            });
            self.on_audio(audio, false, tail).await?;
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
            self.on_tool_call_list(tool_calls).await?;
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
