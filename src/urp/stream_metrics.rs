use crate::error::AppError;
use crate::upstream::{FailureResponse, UpstreamErrorFields};
use crate::urp;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Mutex;

#[derive(Clone, Debug, serde::Serialize)]
pub(crate) struct StreamTerminalError {
    pub(crate) code: String,
    pub(crate) message: String,
    pub(crate) http_status: u16,
    pub(crate) error_type: Option<String>,
    pub(crate) param: Option<String>,
}

#[derive(Default)]
pub(crate) struct ResponseBillingFields {
    pub(crate) service_tier: Option<String>,
    pub(crate) inference_geo: Option<String>,
}

impl ResponseBillingFields {
    pub(crate) fn from_json(value: &Value) -> Self {
        Self {
            service_tier: response_service_tier(value).map(str::to_owned),
            inference_geo: response_inference_geo(value).map(str::to_owned),
        }
    }

    pub(crate) fn observe(&mut self, service_tier: Option<&str>, inference_geo: Option<&str>) {
        for (recorded, observed) in [
            (&mut self.service_tier, service_tier),
            (&mut self.inference_geo, inference_geo),
        ] {
            if let Some(observed) = observed
                && recorded.as_deref() != Some(observed)
            {
                *recorded = Some(observed.to_owned());
            }
        }
    }
}

#[derive(Clone, Debug, Default, serde::Serialize)]
pub(crate) struct StreamTerminalDiagnostics {
    pub(crate) saw_done_sentinel: bool,
    pub(crate) terminal_event: Option<String>,
    pub(crate) terminal_finish_reason: Option<String>,
    pub(crate) synthetic_terminal_emitted: bool,
    pub(crate) terminal_error: Option<StreamTerminalError>,
    #[serde(skip)]
    pub(crate) upstream_error_code: Option<String>,
    #[serde(skip)]
    pub(crate) upstream_error_type: Option<String>,
    #[serde(skip)]
    pub(crate) reported_error: UpstreamErrorFields,
    #[serde(skip)]
    pub(crate) upstream_response: FailureResponse,
}

impl StreamTerminalDiagnostics {
    pub(crate) fn upstream_error_fields(&self) -> (Option<&str>, Option<&str>) {
        let diagnostic = self.terminal_error.as_ref();
        (
            self.upstream_error_code
                .as_deref()
                .or_else(|| diagnostic.map(|error| error.code.as_str())),
            self.upstream_error_type
                .as_deref()
                .or_else(|| diagnostic.and_then(|error| error.error_type.as_deref())),
        )
    }

    pub(crate) fn apply_failure_evidence(&mut self, error: &mut AppError) {
        error.actual_upstream_status = self.upstream_response.status();
        if self.reported_error.is_reported() {
            error.reported_error = std::mem::take(&mut self.reported_error);
        }
    }
}

#[derive(Default)]
pub(crate) struct StreamRuntimeMetrics {
    pub(crate) ttfb_ms: Option<u64>,
    pub(crate) ttft_ms: Option<u64>,
    pub(crate) usage: Option<urp::Usage>,
    pub(crate) response_id: Option<String>,
    pub(crate) response_billing_fields: ResponseBillingFields,
    pub(crate) response_model: Option<String>,
    pub(crate) response_model_terminal: bool,
    pub(crate) terminal: StreamTerminalDiagnostics,
    pub(crate) estimated_output_tokens: u64,
    // Feeds the usage-less billing estimate, never the TPS calculation.
    pub(crate) visible_output_bytes: u64,
}

fn has_encrypted_reasoning(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::Object(fields)) => !fields.is_empty(),
        Some(Value::Number(_) | Value::Bool(_)) => true,
    }
}

fn has_reasoning(content: Option<&str>, summary: Option<&str>, encrypted: Option<&Value>) -> bool {
    content.is_some_and(|text| !text.is_empty())
        || summary.is_some_and(|text| !text.is_empty())
        || has_encrypted_reasoning(encrypted)
}

fn node_has_token(node: &urp::Node) -> bool {
    use urp::Node;
    match node {
        Node::Text { content, .. } | Node::Refusal { content, .. } => !content.is_empty(),
        Node::Reasoning {
            content,
            summary,
            encrypted,
            ..
        } => has_reasoning(content.as_deref(), summary.as_deref(), encrypted.as_ref()),
        Node::Image { .. } | Node::Audio { .. } | Node::File { .. } | Node::ToolCall { .. } => true,
        Node::ProviderItem { item_type, .. } => item_type.ends_with("_call"),
        Node::ToolResult { .. } | Node::NextDownstreamEnvelopeExtra { .. } => false,
    }
}

pub(crate) fn stream_event_is_first_token(event: &urp::UrpStreamEvent) -> bool {
    use urp::{NodeDelta, NodeHeader, UrpStreamEvent};
    match event {
        UrpStreamEvent::NodeStart { header, .. } => match header {
            NodeHeader::ToolCall { .. } => true,
            NodeHeader::ProviderItem { item_type, .. } => item_type.ends_with("_call"),
            NodeHeader::Reasoning { encrypted, .. } => has_encrypted_reasoning(encrypted.as_ref()),
            _ => false,
        },
        UrpStreamEvent::NodeDelta { delta, .. } => match delta {
            NodeDelta::Text { content, .. } | NodeDelta::Refusal { content, .. } => {
                !content.is_empty()
            }
            NodeDelta::Reasoning {
                content,
                summary,
                encrypted,
                ..
            } => has_reasoning(content.as_deref(), summary.as_deref(), encrypted.as_ref()),
            NodeDelta::ToolCallArguments { arguments } => !arguments.is_empty(),
            NodeDelta::Image { .. } | NodeDelta::Audio { .. } | NodeDelta::File { .. } => true,
            NodeDelta::ProviderItem { .. } => false,
        },
        UrpStreamEvent::NodeDone { node, .. } => node_has_token(node),
        UrpStreamEvent::ResponseDone { output, .. } => {
            output.iter().any(|entry| node_has_token(&entry.node))
        }
        UrpStreamEvent::ResponseStart { .. }
        | UrpStreamEvent::ProviderControl { .. }
        | UrpStreamEvent::Error { .. } => false,
    }
}

pub(crate) async fn mark_stream_ttft_if_needed(
    pending: &mut Option<(std::time::Instant, Arc<Mutex<StreamRuntimeMetrics>>)>,
    event: &urp::UrpStreamEvent,
) {
    if let Some((started_at, metrics)) = pending.as_ref()
        && stream_event_is_first_token(event)
    {
        let elapsed = started_at.elapsed().as_millis() as u64;
        metrics.lock().await.ttft_ms.get_or_insert(elapsed);
        *pending = None;
    }
}

/// Records TTFB on the first call only: `pending_started_at` is taken so later events skip the
/// metrics lock entirely.
pub(crate) async fn mark_stream_ttfb_if_needed(
    pending_started_at: &mut Option<std::time::Instant>,
    runtime_metrics: &Option<Arc<Mutex<StreamRuntimeMetrics>>>,
) {
    let Some(started_at) = pending_started_at.take() else {
        return;
    };
    let Some(runtime_metrics) = runtime_metrics.as_ref() else {
        return;
    };
    let mut guard = runtime_metrics.lock().await;
    if guard.ttfb_ms.is_none() {
        guard.ttfb_ms = Some(started_at.elapsed().as_millis() as u64);
    }
}

/// Runtime-metric updates observed for one upstream stream event, applied by
/// `record_stream_chunk_metrics` under a single lock acquisition.
#[derive(Default)]
pub(crate) struct StreamChunkMetrics<'a> {
    pub(crate) ttfb_ms: Option<u64>,
    pub(crate) done_sentinel: bool,
    pub(crate) response_service_tier: Option<&'a str>,
    pub(crate) response_inference_geo: Option<&'a str>,
    /// Non-terminal observation; same semantics as `record_observed_upstream_response_model(.., false)`.
    pub(crate) response_model: Option<&'a str>,
    pub(crate) usage: Option<urp::Usage>,
    pub(crate) visible_output_bytes: u64,
}

pub(crate) async fn record_stream_chunk_metrics(
    runtime_metrics: &Option<Arc<Mutex<StreamRuntimeMetrics>>>,
    chunk: StreamChunkMetrics<'_>,
) {
    let StreamChunkMetrics {
        ttfb_ms,
        done_sentinel,
        response_service_tier,
        response_inference_geo,
        response_model,
        usage,
        visible_output_bytes,
    } = chunk;
    let response_model = response_model.and_then(non_empty_trimmed);
    if ttfb_ms.is_none()
        && !done_sentinel
        && response_service_tier.is_none()
        && response_inference_geo.is_none()
        && response_model.is_none()
        && usage.is_none()
        && visible_output_bytes == 0
    {
        return;
    }
    let Some(runtime_metrics) = runtime_metrics.as_ref() else {
        return;
    };
    let mut guard = runtime_metrics.lock().await;
    if guard.ttfb_ms.is_none() {
        guard.ttfb_ms = ttfb_ms;
    }
    if done_sentinel {
        guard.terminal.saw_done_sentinel = true;
    }
    guard
        .response_billing_fields
        .observe(response_service_tier, response_inference_geo);
    if let Some(model) = response_model {
        apply_observed_upstream_response_model(&mut guard, model, false);
    }
    if let Some(usage) = usage {
        apply_stream_usage(&mut guard, usage);
    }
    guard.visible_output_bytes = guard
        .visible_output_bytes
        .saturating_add(visible_output_bytes);
}

pub(crate) async fn record_stream_usage_if_present(
    runtime_metrics: &Option<Arc<Mutex<StreamRuntimeMetrics>>>,
    usage: Option<urp::Usage>,
) {
    let Some(usage) = usage else {
        return;
    };
    let Some(runtime_metrics) = runtime_metrics.as_ref() else {
        return;
    };
    apply_stream_usage(&mut *runtime_metrics.lock().await, usage);
}

fn apply_stream_usage(metrics: &mut StreamRuntimeMetrics, usage: urp::Usage) {
    let replace = match metrics.usage.as_ref() {
        Some(existing) => usage.total_tokens() >= existing.total_tokens(),
        None => true,
    };
    if replace {
        metrics.usage = Some(usage);
    }
}

pub(crate) async fn record_stream_response_id(
    runtime_metrics: &Option<Arc<Mutex<StreamRuntimeMetrics>>>,
    response_id: &str,
) {
    let response_id = response_id.trim();
    if response_id.is_empty() {
        return;
    }
    let Some(runtime_metrics) = runtime_metrics.as_ref() else {
        return;
    };
    runtime_metrics.lock().await.response_id = Some(response_id.to_string());
}

pub(crate) fn non_empty_trimmed(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()).then_some(value)
}

pub(crate) fn first_map_string<'a>(
    map: &'a HashMap<String, Value>,
    fields: &[&str],
) -> Option<&'a str> {
    fields.iter().find_map(|field| {
        map.get(*field)
            .and_then(Value::as_str)
            .and_then(non_empty_trimmed)
    })
}

fn first_json_string_field<'a>(value: &'a Value, fields: &[&str]) -> Option<&'a str> {
    fields.iter().find_map(|field| {
        value
            .get(*field)
            .and_then(Value::as_str)
            .and_then(non_empty_trimmed)
    })
}

fn response_billing_field<'a>(
    value: &'a Value,
    envelope_fields: &[&str],
    usage_fields: &[&str],
) -> Option<&'a str> {
    let response = value.get("response");
    let message = value.get("message");
    [Some(value), response, message]
        .into_iter()
        .flatten()
        .find_map(|obj| first_json_string_field(obj, envelope_fields))
        .or_else(|| {
            [Some(value), message, response]
                .into_iter()
                .flatten()
                .find_map(|obj| {
                    ["usage", "usageMetadata"]
                        .into_iter()
                        .find_map(|key| first_json_string_field(obj.get(key)?, usage_fields))
                })
        })
}

pub(crate) fn response_service_tier(value: &Value) -> Option<&str> {
    response_billing_field(
        value,
        &["service_tier", "serviceTier", "speed"],
        &["speed", "service_tier", "serviceTier"],
    )
}

pub(crate) fn response_inference_geo(value: &Value) -> Option<&str> {
    response_billing_field(value, &["inference_geo"], &["inference_geo"])
}

pub(crate) fn usage_service_tier(usage: &urp::Usage) -> Option<&str> {
    first_map_string(&usage.extra_body, &["speed", "service_tier"])
}

pub(crate) async fn record_stream_response_billing_fields(
    runtime_metrics: Option<&Mutex<StreamRuntimeMetrics>>,
    response: &Value,
) {
    let Some(runtime_metrics) = runtime_metrics else {
        return;
    };
    let service_tier = response_service_tier(response);
    let inference_geo = response_inference_geo(response);
    if service_tier.is_some() || inference_geo.is_some() {
        runtime_metrics
            .lock()
            .await
            .response_billing_fields
            .observe(service_tier, inference_geo);
    }
}

pub(crate) async fn record_observed_upstream_response_model(
    runtime_metrics: &Option<Arc<Mutex<StreamRuntimeMetrics>>>,
    model: &str,
    terminal: bool,
) {
    let model = model.trim();
    if model.is_empty() {
        return;
    }
    let Some(runtime_metrics) = runtime_metrics.as_ref() else {
        return;
    };
    apply_observed_upstream_response_model(&mut *runtime_metrics.lock().await, model, terminal);
}

/// `model` must already be trimmed and non-empty.
fn apply_observed_upstream_response_model(
    metrics: &mut StreamRuntimeMetrics,
    model: &str,
    terminal: bool,
) {
    if metrics.response_model_terminal && !terminal {
        return;
    }
    if terminal || metrics.response_model.is_none() {
        metrics.response_model = Some(model.to_string());
        metrics.response_model_terminal = terminal;
    }
}

pub(crate) async fn record_cumulative_stream_usage_snapshot(
    runtime_metrics: &Option<Arc<Mutex<StreamRuntimeMetrics>>>,
    usage: Option<urp::Usage>,
) {
    let Some(usage) = usage else {
        return;
    };
    let Some(runtime_metrics) = runtime_metrics.as_ref() else {
        return;
    };
    runtime_metrics.lock().await.usage = Some(usage);
}

pub(crate) async fn latest_stream_usage_snapshot(
    runtime_metrics: &Option<Arc<Mutex<StreamRuntimeMetrics>>>,
) -> Option<urp::Usage> {
    let runtime_metrics = runtime_metrics.as_ref()?;
    let guard = runtime_metrics.lock().await;
    guard.usage.clone()
}

pub(crate) async fn record_stream_done_sentinel(
    runtime_metrics: &Option<Arc<Mutex<StreamRuntimeMetrics>>>,
) {
    let Some(runtime_metrics) = runtime_metrics.as_ref() else {
        return;
    };
    let mut guard = runtime_metrics.lock().await;
    guard.terminal.saw_done_sentinel = true;
}

pub(crate) async fn increment_estimated_output_tokens(
    runtime_metrics: &Option<Arc<Mutex<StreamRuntimeMetrics>>>,
    chars: u64,
) {
    let Some(runtime_metrics) = runtime_metrics.as_ref() else {
        return;
    };
    let mut guard = runtime_metrics.lock().await;
    guard.estimated_output_tokens += chars.div_ceil(4);
}

pub(crate) async fn record_visible_output_delta(
    runtime_metrics: &Option<Arc<Mutex<StreamRuntimeMetrics>>>,
    content: &str,
) {
    if content.is_empty() {
        return;
    }
    let Some(runtime_metrics) = runtime_metrics.as_ref() else {
        return;
    };
    let mut guard = runtime_metrics.lock().await;
    guard.visible_output_bytes = guard
        .visible_output_bytes
        .saturating_add(crate::payload::text_len(content) as u64);
}

pub(crate) async fn record_visible_stream_event_delta(
    runtime_metrics: &Option<Arc<Mutex<StreamRuntimeMetrics>>>,
    event: &urp::UrpStreamEvent,
) {
    let content = match event {
        urp::UrpStreamEvent::NodeDelta {
            delta:
                urp::NodeDelta::Text {
                    signature: _,
                    citations: _,
                    logprobs: _,
                    content,
                },
            ..
        }
        | urp::UrpStreamEvent::NodeDelta {
            delta: urp::NodeDelta::Refusal { content, .. },
            ..
        } => content.as_str(),
        _ => return,
    };
    record_visible_output_delta(runtime_metrics, content).await;
}

pub(crate) async fn record_stream_terminal_event(
    runtime_metrics: &Option<Arc<Mutex<StreamRuntimeMetrics>>>,
    event: &str,
    finish_reason: Option<&str>,
) {
    let Some(runtime_metrics) = runtime_metrics.as_ref() else {
        return;
    };
    let mut guard = runtime_metrics.lock().await;
    guard.terminal.terminal_event = Some(event.to_string());
    if let Some(reason) = finish_reason
        .map(str::trim)
        .filter(|reason| !reason.is_empty())
    {
        guard.terminal.terminal_finish_reason = Some(reason.to_string());
    }
}

pub(crate) async fn record_stream_terminal_error(
    runtime_metrics: &Option<Arc<Mutex<StreamRuntimeMetrics>>>,
    event: &str,
    error: StreamTerminalError,
) {
    record_stream_upstream_terminal_error(
        runtime_metrics,
        event,
        error,
        None,
        None,
        UpstreamErrorFields::default(),
    )
    .await;
}

pub(crate) async fn record_stream_upstream_terminal_error(
    runtime_metrics: &Option<Arc<Mutex<StreamRuntimeMetrics>>>,
    event: &str,
    error: StreamTerminalError,
    code: Option<&str>,
    error_type: Option<&str>,
    reported_error: UpstreamErrorFields,
) {
    let Some(runtime_metrics) = runtime_metrics.as_ref() else {
        return;
    };
    let mut guard = runtime_metrics.lock().await;
    // Some protocol decoders use one field for the displayed code instead of retaining both.
    guard.terminal.upstream_error_code = code.filter(|code| *code != error.code).map(str::to_owned);
    guard.terminal.upstream_error_type = error_type
        .filter(|value| Some(*value) != error.error_type.as_deref())
        .map(str::to_owned);
    guard.terminal.terminal_event = Some(event.to_string());
    guard.terminal.reported_error = reported_error;
    guard.terminal.terminal_error = Some(error);
}
