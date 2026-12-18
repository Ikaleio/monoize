//! Frame parsing, response start, and dispatch of one upstream event to its handler.

use super::errors::{Rejection, is_terminal, native_error, validate_event};
use super::state::{Flow, ResponsesStreamDecoder};
use crate::payload::sse::FrameData;
use crate::urp::decode::openai_responses::parse_usage_from_responses;
use crate::urp::decode::split_extra;
use crate::urp::stream_metrics::{
    mark_stream_ttfb_if_needed, record_observed_upstream_response_model,
    record_stream_done_sentinel, record_stream_response_billing_fields, record_stream_response_id,
    record_stream_terminal_event, record_stream_upstream_terminal_error,
    record_stream_usage_if_present,
};
use crate::urp::usage::parse_usage_from_responses_object;
use crate::urp::{
    Node, NodeDelta, RESPONSES_DISCARD_REQUESTED_FRAME, RESPONSES_IN_PROGRESS_CONTROL,
    RESPONSES_STREAM_START_SOURCE_EXTRA_KEY, UrpStreamEvent, is_internal_control,
};
use serde::de::{self, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value, json};
use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;

#[derive(Clone, Copy, PartialEq, Eq)]
enum FastResponsesDeltaKind {
    OutputText,
    FunctionCallArgs,
}

struct FastResponsesDelta<'a> {
    kind: FastResponsesDeltaKind,
    delta: Cow<'a, str>,
    item_id: Option<Cow<'a, str>>,
    output_index: u64,
    content_index: u64,
    obfuscation: Option<Cow<'a, str>>,
}

use super::super::CowStr;

struct EmptyOrNullLogprobs;
impl<'de> de::Deserialize<'de> for EmptyOrNullLogprobs {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = EmptyOrNullLogprobs;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("null or empty array")
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(EmptyOrNullLogprobs)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                if seq.next_element::<IgnoredAny>()?.is_some() {
                    return Err(de::Error::custom("non-empty logprobs"));
                }
                Ok(EmptyOrNullLogprobs)
            }
        }
        d.deserialize_any(V)
    }
}

impl<'de: 'a, 'a> de::Deserialize<'de> for FastResponsesDelta<'a> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = FastResponsesDelta<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("Responses delta event")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut kind: Option<FastResponsesDeltaKind> = None;
                let mut delta: Option<Cow<'de, str>> = None;
                let mut item_id: Option<Cow<'de, str>> = None;
                let mut output_index: Option<u64> = None;
                let mut content_index: u64 = 0;
                let mut obfuscation: Option<Cow<'de, str>> = None;
                while let Some(key) = map.next_key::<&'de str>()? {
                    match key {
                        "type" => {
                            let s = map.next_value::<CowStr<'de>>()?.0;
                            kind = match s.as_ref() {
                                "response.output_text.delta" => {
                                    Some(FastResponsesDeltaKind::OutputText)
                                }
                                "response.function_call_arguments.delta" => {
                                    Some(FastResponsesDeltaKind::FunctionCallArgs)
                                }
                                _ => return Err(de::Error::custom("fallback")),
                            };
                        }
                        "delta" => {
                            delta = Some(map.next_value::<CowStr<'de>>()?.0);
                        }
                        "item_id" => {
                            let s = map.next_value::<CowStr<'de>>()?.0;
                            if !s.is_empty() {
                                item_id = Some(s);
                            }
                        }
                        "output_index" => {
                            output_index = Some(map.next_value::<u64>()?);
                        }
                        "content_index" | "part_index" => {
                            content_index = map.next_value::<u64>()?;
                        }
                        "sequence_number" => {
                            let _ = map.next_value::<IgnoredAny>()?;
                        }
                        "logprobs" => {
                            let _ = map.next_value::<EmptyOrNullLogprobs>()?;
                        }
                        "obfuscation" => {
                            obfuscation = Some(map.next_value::<CowStr<'de>>()?.0);
                        }
                        _ => return Err(de::Error::custom("fallback")),
                    }
                }
                let (Some(kind), Some(delta), Some(output_index)) = (kind, delta, output_index)
                else {
                    return Err(de::Error::custom("missing required delta fields"));
                };
                if delta.is_empty() {
                    return Err(de::Error::custom("empty delta"));
                }
                Ok(FastResponsesDelta {
                    kind,
                    delta,
                    item_id,
                    output_index,
                    content_index,
                    obfuscation,
                })
            }
        }
        d.deserialize_map(V)
    }
}

fn is_start(event: &str) -> bool {
    matches!(event, "response.created" | "response.in_progress")
}

fn is_output_event(event: &str) -> bool {
    [
        "response.output_",
        "response.content_part.",
        "response.reasoning_",
        "response.function_call_",
        "response.custom_tool_call_",
        "response.refusal.",
        "response.audio.",
        "response.image_generation",
        "image_generation.",
    ]
    .iter()
    .any(|prefix| event.starts_with(prefix))
}

impl ResponsesStreamDecoder {
    pub(super) async fn on_frame(&mut self, mut event_name: String, data: FrameData) -> Flow {
        if is_internal_control(&event_name) {
            if event_name == RESPONSES_DISCARD_REQUESTED_FRAME {
                self.discard_requested = data.as_str().is_some_and(|text| text.trim() == "true");
            }
            return Flow::Continue;
        }
        mark_stream_ttfb_if_needed(&mut self.started_at, &self.metrics).await;
        if data.is_done() {
            record_stream_done_sentinel(&self.metrics).await;
            return Flow::End;
        }
        if self.start_sent
            && matches!(
                event_name.as_str(),
                "" | "message"
                    | "response.output_text.delta"
                    | "response.function_call_arguments.delta"
            )
            && let Some(raw) = data.as_bytes_slice()
            && let Ok(fast) = serde_json::from_slice::<FastResponsesDelta<'_>>(raw)
        {
            let expected_name = match fast.kind {
                FastResponsesDeltaKind::OutputText => "response.output_text.delta",
                FastResponsesDeltaKind::FunctionCallArgs => {
                    "response.function_call_arguments.delta"
                }
            };
            if (event_name.is_empty() || event_name == "message" || event_name == expected_name)
                && self.try_apply_fast_delta(fast).await
            {
                return Flow::Continue;
            }
        }
        let data: Value = match data.into_json() {
            Ok(value) => value,
            Err((error, data)) => {
                let extra_body = HashMap::from([
                    ("event_name".to_string(), json!(event_name)),
                    ("raw_data".to_string(), json!(data)),
                ]);
                let message = format!("invalid JSON in upstream Responses event: {error}");
                return self
                    .protocol_error("responses_invalid_sse_json", message, None, extra_body)
                    .await;
            }
        };
        if (event_name.is_empty() || event_name == "message")
            && let Some(kind) = data
                .get("type")
                .and_then(Value::as_str)
                .filter(|kind| !kind.is_empty())
        {
            event_name = kind.to_string();
        }
        if let Err(Rejection { code, message }) = validate_event(&event_name, &data) {
            let envelope = json!({
                "error": { "code": code, "type": "upstream_protocol_error", "message": message }
            });
            return self.fail_native(code, "error", &envelope, false).await;
        }
        if self.pending_event.is_some()
            && event_name.starts_with("response.")
            && let Some(start) = self.pending_event.take()
        {
            metrics::histogram!("monoize_responses_first_event_seconds")
                .record(start.elapsed().as_secs_f64());
        }
        if self.pending_text.is_some()
            && event_name == "response.output_text.delta"
            && data
                .get("delta")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty())
            && let Some(start) = self.pending_text.take()
        {
            metrics::histogram!("monoize_responses_first_text_seconds")
                .record(start.elapsed().as_secs_f64());
        }
        self.observe(&event_name, &data).await;
        let bare_error = data.get("error").is_some_and(|error| !error.is_null())
            && data.get("response").is_none();
        if event_name == "error" || bare_error {
            return self
                .fail_native(&event_name, &event_name, &data, true)
                .await;
        }
        if event_name == "response.failed" {
            let error = native_error(&event_name, &data, true);
            record_stream_upstream_terminal_error(
                &self.metrics,
                &event_name,
                error.terminal,
                None,
                None,
                error.reported_error,
            )
            .await;
        }
        if is_terminal(&event_name) {
            return self.on_terminal(event_name, &data).await;
        }
        let events = self.map_event(&event_name, data);
        self.send_all(events).await;
        Flow::Continue
    }

    async fn try_apply_fast_delta(&mut self, fast: FastResponsesDelta<'_>) -> bool {
        match fast.kind {
            FastResponsesDeltaKind::OutputText => {
                let Some(item) = self.items.get_mut(&fast.output_index) else {
                    return false;
                };
                if let Some(id) = fast.item_id.as_deref() {
                    item.set_id(Some(id));
                }
                let Some(slot) = item.content.get_mut(&fast.content_index) else {
                    return false;
                };
                let (Some(node_index), false, Some(Node::Text { content, .. })) =
                    (slot.node_index, slot.done, slot.node.as_mut())
                else {
                    return false;
                };
                if let Some(start) = self.pending_event.take() {
                    metrics::histogram!("monoize_responses_first_event_seconds")
                        .record(start.elapsed().as_secs_f64());
                }
                if let Some(start) = self.pending_text.take() {
                    metrics::histogram!("monoize_responses_first_text_seconds")
                        .record(start.elapsed().as_secs_f64());
                }
                let text = fast.delta.into_owned();
                content.push_str(&text);
                self.pending_visible_output_bytes = self
                    .pending_visible_output_bytes
                    .saturating_add(text.len() as u64);
                let mut extra_body = HashMap::new();
                if let Some(obfuscation) = fast.obfuscation {
                    extra_body.insert(
                        "obfuscation".to_string(),
                        Value::String(obfuscation.into_owned()),
                    );
                }
                self.send(UrpStreamEvent::NodeDelta {
                    node_index,
                    delta: NodeDelta::Text {
                        logprobs: None,
                        citations: Vec::new(),
                        signature: None,
                        content: text,
                    },
                    usage: None,
                    extra_body,
                })
                .await;
                true
            }
            FastResponsesDeltaKind::FunctionCallArgs => {
                let Some(item) = self.items.get_mut(&fast.output_index) else {
                    return false;
                };
                if !item.started
                    || item.node_done
                    || item.node_index.is_none()
                    || item.call.is_none()
                {
                    return false;
                }
                if let Some(id) = fast.item_id.as_deref() {
                    item.set_id(Some(id));
                }
                let node_index = item.node_index.unwrap();
                let call = item.call.as_mut().unwrap();
                if let Some(start) = self.pending_event.take() {
                    metrics::histogram!("monoize_responses_first_event_seconds")
                        .record(start.elapsed().as_secs_f64());
                }
                let arguments = fast.delta.into_owned();
                call.arguments.push_str(&arguments);
                let mut extra_body = HashMap::new();
                if let Some(obfuscation) = fast.obfuscation {
                    extra_body.insert(
                        "obfuscation".to_string(),
                        Value::String(obfuscation.into_owned()),
                    );
                }
                self.send(UrpStreamEvent::NodeDelta {
                    node_index,
                    delta: NodeDelta::ToolCallArguments { arguments },
                    usage: None,
                    extra_body,
                })
                .await;
                true
            }
        }
    }

    /// Records response-level metrics and sends the response start before the first event
    /// that implies one.
    async fn observe(&mut self, event_name: &str, data: &Value) {
        record_stream_response_billing_fields(self.metrics.as_deref(), data).await;
        let response = data.get("response").and_then(Value::as_object);
        if let Some(id) = response
            .and_then(|response| response.get("id"))
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        {
            self.response_id = id.to_string();
            record_stream_response_id(&self.metrics, id).await;
        }
        let terminal = is_terminal(event_name);
        if let Some(model) = response
            .and_then(|response| response.get("model"))
            .and_then(Value::as_str)
            .or_else(|| data.get("model").and_then(Value::as_str))
        {
            record_observed_upstream_response_model(&self.metrics, model, terminal).await;
        }
        if self.start_sent
            && event_name == "response.in_progress"
            && let Some(source) = response
        {
            self.send(UrpStreamEvent::ProviderControl {
                protocol: "responses".to_string(),
                event_name: RESPONSES_IN_PROGRESS_CONTROL.to_string(),
                data: Value::Object(source.clone()),
                extra_body: HashMap::new(),
            })
            .await;
        }
        if !self.start_sent && (is_start(event_name) || terminal || is_output_event(event_name)) {
            self.send_start(is_start(event_name), response).await;
        }
        record_stream_usage_if_present(&self.metrics, parse_usage_from_responses_object(data))
            .await;
    }

    /// PR5d: a native start keeps the upstream start object's unknown members; any other first
    /// event opens a synthesized in-progress envelope.
    async fn send_start(&mut self, native: bool, source: Option<&Map<String, Value>>) {
        let model = source
            .and_then(|source| source.get("model"))
            .and_then(Value::as_str)
            .filter(|model| !model.is_empty())
            .map_or_else(|| self.request_model.clone(), str::to_string);
        let created_at = source.and_then(|source| {
            source
                .get("created_at")
                .or_else(|| source.get("created"))
                .and_then(Value::as_i64)
        });
        let extra_body = if native {
            let mut extra = source.map_or_else(HashMap::new, |source| {
                split_extra(
                    source,
                    &[
                        "id",
                        "model",
                        "created_at",
                        "created",
                        "output",
                        "usage",
                        "status",
                        "incomplete_details",
                        "error",
                    ],
                )
            });
            extra.insert(
                RESPONSES_STREAM_START_SOURCE_EXTRA_KEY.to_string(),
                json!({}),
            );
            extra
        } else {
            HashMap::from([
                ("object".to_string(), json!("response")),
                ("status".to_string(), json!("in_progress")),
                ("output".to_string(), json!([])),
            ])
        };
        self.send(UrpStreamEvent::ResponseStart {
            usage: source
                .and_then(|source| source.get("usage"))
                .and_then(Value::as_object)
                .map(parse_usage_from_responses),
            id: self.response_id.clone(),
            model,
            created_at,
            extra_body,
        })
        .await;
        self.start_sent = true;
    }

    fn map_event(&mut self, event_name: &str, data: Value) -> Vec<UrpStreamEvent> {
        match event_name {
            "response.created" | "response.in_progress" => Vec::new(),
            "response.output_item.added" => self.on_item_added(&data),
            "response.output_item.done" => self.on_item_done(&data),
            "response.content_part.added" => self.on_part_added(&data),
            "response.content_part.done" => self.on_part_done(&data),
            "response.audio.delta"
            | "response.audio.transcript.delta"
            | "response.audio.done"
            | "response.audio.transcript.done" => self.on_audio(event_name, &data),
            "response.output_text.delta" => self.on_text_delta(&data),
            "response.refusal.delta" => self.on_refusal_delta(&data),
            "response.output_text.annotation.added" => self.on_annotation(&data),
            "response.output_text.done" | "response.refusal.done" => {
                self.on_content_done(event_name, &data)
            }
            "response.reasoning_text.delta"
            | "response.reasoning_text.done"
            | "response.reasoning_summary_text.delta" => self.on_reasoning_delta(event_name, &data),
            "response.reasoning_summary_part.added"
            | "response.reasoning_summary_text.done"
            | "response.reasoning_summary_part.done" => self.on_summary_event(event_name, &data),
            "response.function_call_arguments.delta"
            | "response.custom_tool_call_input.delta"
            | "response.function_call_arguments.done"
            | "response.custom_tool_call_input.done" => self.on_arguments(event_name, &data),
            "image_generation.completed" | "response.image_generation.completed" => {
                self.on_image_completed(&data)
            }
            "image_generation.partial_image"
            | "response.image_generation.partial_image"
            | "response.image_generation_call.in_progress"
            | "response.image_generation_call.generating"
            | "response.image_generation_call.partial_image"
            | "response.image_generation_call.completed" => {
                self.on_image_call_event(event_name, &data)
            }
            _ => vec![UrpStreamEvent::ProviderControl {
                protocol: "responses".to_string(),
                event_name: event_name.to_string(),
                data,
                extra_body: HashMap::new(),
            }],
        }
    }

    /// PR6c: an upstream stream without a terminal response event ends in an error.
    pub(super) async fn finish(&mut self) {
        self.flush_visible_output_bytes().await;
        if let Some(event) = &self.terminal_event {
            record_stream_terminal_event(&self.metrics, event, None).await;
            return;
        }
        let extra_body = HashMap::from([(
            "expected_events".to_string(),
            json!([
                "response.completed",
                "response.incomplete",
                "response.failed",
                "response.cancelled"
            ]),
        )]);
        let message =
            "upstream Responses stream ended without a terminal response event".to_string();
        self.protocol_error(
            "responses_stream_missing_terminal",
            message,
            None,
            extra_body,
        )
        .await;
    }
}
