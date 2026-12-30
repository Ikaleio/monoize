//! Request log wire data and query rules shared by the two consoles.
use crate::{
    error::{AppError, AppResult},
    exact_decimal::Multiplier,
    urp::{TokenCounts, Usage},
};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
pub const REQUEST_LOG_STATUS_PENDING: &str = "pending";
pub const REQUEST_LOG_STATUS_SUCCESS: &str = "success";
pub const REQUEST_LOG_STATUS_ERROR: &str = "error";
pub const REQUEST_LOG_STATUS_CLIENT_GONE: &str = "client_gone";

#[derive(Debug, Default, Serialize)]
pub struct RequestLogProvider {
    pub id: Option<String>,
    pub name: Option<String>,
    pub multiplier: Option<Multiplier>,
}

#[derive(Debug, Default, Serialize)]
pub struct RequestLogChannel {
    pub id: Option<String>,
    pub name: Option<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct RequestLogAffinity {
    pub hit: Option<bool>,
    pub key_hash: Option<String>,
    pub target: Option<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct RequestLogUser {
    pub id: String,
    pub username: Option<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct RequestLogApiKey {
    pub id: Option<String>,
    pub name: Option<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct RequestLogTokens {
    pub input: Option<i64>,
    pub output: Option<i64>,
    pub cache_read: Option<i64>,
    pub cache_creation: Option<i64>,
    pub tool_prompt: Option<i64>,
    pub reasoning: Option<i64>,
    pub accepted_prediction: Option<i64>,
    pub rejected_prediction: Option<i64>,
}

#[derive(Debug, Default, Serialize)]
pub struct RequestLogTiming {
    pub duration_ms: Option<i64>,
    pub ttfb_ms: Option<i64>,
    pub ttft_ms: Option<i64>,
    #[serde(rename = "durationMs")]
    pub duration_ms_alias: Option<i64>,
    pub elapsed_ms: Option<i64>,
    pub latency_ms: Option<i64>,
    #[serde(rename = "ttfbMs")]
    pub ttfb_ms_alias: Option<i64>,
    #[serde(rename = "ttftMs")]
    pub ttft_ms_alias: Option<i64>,
    pub first_token_ms: Option<i64>,
    #[serde(rename = "firstTokenMs")]
    pub first_token_ms_alias: Option<i64>,
}

impl RequestLogTiming {
    pub fn new(duration_ms: Option<i64>, ttfb_ms: Option<i64>, ttft_ms: Option<i64>) -> Self {
        Self {
            duration_ms,
            ttfb_ms,
            ttft_ms,
            duration_ms_alias: duration_ms,
            elapsed_ms: duration_ms,
            latency_ms: duration_ms,
            ttfb_ms_alias: ttfb_ms,
            ttft_ms_alias: ttft_ms,
            first_token_ms: ttft_ms,
            first_token_ms_alias: ttft_ms,
        }
    }
}

#[derive(Debug, Default, Serialize)]
pub struct RequestLogBilling {
    pub charge_nano_usd: Option<String>,
    pub breakdown: Option<Value>,
}

#[derive(Debug, Default, Serialize)]
pub struct RequestLogError {
    pub code: Option<String>,
    pub message: Option<String>,
    pub http_status: Option<i64>,
}

#[derive(Debug, Default, Serialize)]
pub struct RequestLogRow {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub session_ids: Vec<String>,
    pub id: String,
    pub request_id: Option<String>,
    pub created_at: String,
    pub status: String,
    pub is_stream: bool,
    pub model: String,
    pub upstream_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream_response_model: Option<String>,
    pub effective_provider_type: Option<String>,
    pub request_kind: Option<String>,
    pub reasoning_effort: Option<String>,
    pub request_ip: Option<String>,
    pub tried_providers: Option<Value>,
    pub session_affinity_value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream_dispatch: Option<crate::upstream_websocket::UpstreamDispatch>,
    /// The upstream sent the whole text of a stream in one go. Only admins see it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub arrived_at_once: bool,
    pub provider: RequestLogProvider,
    pub channel: RequestLogChannel,
    pub affinity: RequestLogAffinity,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<RequestLogUser>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key: Option<RequestLogApiKey>,
    pub tokens: RequestLogTokens,
    pub timing: RequestLogTiming,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub billing: Option<RequestLogBilling>,
    pub usage: Option<Value>,
    pub error: RequestLogError,
    /// RCV-L1/RCV-L2 (`request-capture-viewer.spec.md`): true iff a
    /// `request_capture_records` row matches this row's `(request_id, user_id)`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_capture: Option<bool>,
}

impl RequestLogRow {
    /// SAN-14 (`spec/upstream-error-sanitization.spec.md`): replace the
    /// admin-tier error detail with its `MASK`ed form before serializing this
    /// row for a non-admin dashboard viewer. Operates on the in-memory copy
    /// only; the stored row is never modified.
    pub fn mask_error_detail_for_non_admin(&mut self) {
        if let Some(message) = self.error.message.as_deref() {
            self.error.message = Some(crate::error_sanitize::mask_sensitive_text(message));
        }
        let Some(Value::Array(items)) = self.tried_providers.as_mut() else {
            return;
        };
        for item in items {
            let Some(obj) = item.as_object_mut() else {
                continue;
            };
            if let Some(error_text) = obj.get("error").and_then(Value::as_str) {
                let masked = crate::error_sanitize::mask_sensitive_text(error_text);
                obj.insert("error".to_string(), Value::String(masked));
            }
        }
    }
    /// RL-API15: removes upstream details that only admins read: the actual
    /// upstream response model, how the input was sent and how the text came.
    pub fn hide_admin_details(&mut self) {
        self.upstream_response_model = None;
        self.upstream_dispatch = None;
        self.arrived_at_once = false;
    }
}

/// Record the requested name even if this request ends before we get token counts.
pub fn redirect_metadata(requested: Option<&str>) -> Option<Value> {
    requested.map(|model| json!({"requested_model": &model[..model.floor_char_boundary(4096)]}))
}

/// `usage_breakdown_json` version 1. `counts` holds the [`Usage::total`] of `usage`.
pub fn update_usage_breakdown(slot: &mut Option<Value>, usage: &Usage, counts: &TokenCounts) {
    let used = |count: Option<u64>| count.filter(|count| *count > 0);
    let input = counts.input_by_medium.clone().unwrap_or_default();
    let cached = counts.cache_read_by_medium.clone().unwrap_or_default();
    let output = counts.output_by_medium.clone().unwrap_or_default();
    let cache = counts
        .cache_read
        .unwrap_or(0)
        .saturating_add(counts.cache_write.unwrap_or(0));
    let unknown: Map<String, Value> = usage
        .native
        .iter()
        .flat_map(|native| native.unknown())
        .map(|(path, value)| (path, value.clone()))
        .collect();
    let mut breakdown = json!({
        "version": 1,
        "input": {
            "total_tokens": counts.input,
            "uncached_tokens": counts.input.map(|input| input.saturating_sub(cache)),
            "text_tokens": input.text,
            "cached_text_tokens": cached.text,
            "cached_tokens": used(counts.cache_read),
            "cache_creation_tokens": used(counts.cache_write),
            "cache_creation_5m_tokens": used(counts.cache_write_5m),
            "cache_creation_1h_tokens": used(counts.cache_write_1h),
            "cache_creation_30m_tokens": counts.cache_write_30m,
            "cache_creation_12h_tokens": counts.cache_write_12h,
            "audio_tokens": input.audio,
            "cached_audio_tokens": cached.audio,
            "image_tokens": input.image,
            "cached_image_tokens": cached.image
        },
        "output": {
            "total_tokens": counts.output,
            "non_reasoning_tokens": counts
                .output
                .map(|output| output.saturating_sub(counts.reasoning.unwrap_or(0))),
            "text_tokens": output.text,
            "reasoning_tokens": used(counts.reasoning),
            "audio_tokens": output.audio,
            "image_tokens": output.image
        },
        "raw_usage_extra": unknown
    });
    if let Some(model) = slot.as_mut().and_then(|v| v.get_mut("requested_model")) {
        breakdown["requested_model"] = model.take();
    }
    *slot = Some(breakdown);
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestLogView {
    #[default]
    Full,
    Page,
    Summary,
}

#[derive(serde::Serialize)]
pub struct RequestLogList<T = RequestLogRow> {
    pub data: Vec<T>,
    #[serde(flatten)]
    pub totals: Option<RequestLogTotals>,
    pub limit: i64,
    pub offset: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

#[derive(Clone, serde::Serialize)]
pub struct RequestLogTotals {
    pub total: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_charge_nano_usd: Option<String>,
}

#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct RequestLogCursor {
    pub ms: Option<i64>,
    pub created_at: String,
    pub id: String,
}

#[derive(Debug, Deserialize)]
pub struct RequestLogsQuery {
    #[serde(default = "default_logs_limit")]
    pub limit: i64,
    #[serde(default)]
    pub offset: i64,
    #[serde(default)]
    pub view: RequestLogView,
    pub cursor: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub api_key_id: Option<String>,
    #[serde(default)]
    pub channel_id: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub search: Option<String>,
    #[serde(flatten)]
    pub exact: RequestLogSearch,
    #[serde(default)]
    pub time_from: Option<String>,
    #[serde(default)]
    pub time_to: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
}

fn default_logs_limit() -> i64 {
    50
}

/// Exact predicates in addition to the text, model and time filters.
#[derive(Debug, Default, serde::Deserialize)]
pub struct RequestLogSearch {
    pub request_id: Option<String>,
    pub session_id: Option<String>,
    /// A pasted UUID can identify either a Monoize request or a downstream session.
    pub trace_id: Option<String>,
    pub usage: Option<String>,
}

pub fn usage_terms(text: &str) -> impl Iterator<Item = Option<(&str, i64)>> {
    text.split(',').enumerate().map(|(index, item)| {
        let (name, value) = item.split_once(':')?;
        let count = value.parse::<i64>().ok()?;
        if index >= 8 || !(0..=9_007_199_254_740_991).contains(&count) {
            return None;
        }
        matches!(
            name,
            "any" | "input" | "output" | "read" | "write" | "reason" | "tokens" | "uncached"
        )
        .then_some((name, count))
    })
}

impl RequestLogSearch {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self
            .request_id
            .as_ref()
            .is_some_and(|id| id.is_empty() || id.len() > 512 || id.chars().any(char::is_control))
        {
            return Err("request_id");
        }
        if self
            .session_id
            .as_ref()
            .is_some_and(|id| crate::client_sessions::normalize(id).is_none())
        {
            return Err("session_id");
        }
        if self
            .trace_id
            .as_ref()
            .is_some_and(|id| id.len() != 36 || uuid::Uuid::try_parse(id).is_err())
        {
            return Err("trace_id");
        }
        if self
            .usage
            .as_deref()
            .is_some_and(|usage| usage_terms(usage).any(|item| item.is_none()))
        {
            return Err("usage");
        }
        Ok(())
    }
}
fn request_log_model_filter_max_terms() -> usize {
    crate::runtime_settings::current().request_log_model_filter_max_terms
}

pub fn validate_request_log_model_filter_with_limit(
    model: Option<&str>,
    max_terms: usize,
) -> Result<(), String> {
    let over_limit = model.is_some_and(|value| {
        value
            .split(',')
            .map(str::trim)
            .filter(|term| !term.is_empty())
            .take(max_terms.saturating_add(1))
            .count()
            > max_terms
    });
    if over_limit {
        return Err(format!(
            "request log model filter exceeds the maximum of {max_terms} terms"
        ));
    }
    Ok(())
}

pub fn validate_request_log_model_filter(model: Option<&str>) -> Result<(), String> {
    validate_request_log_model_filter_with_limit(model, request_log_model_filter_max_terms())
}

fn validate_request_log_time_filters(query: &RequestLogsQuery) -> AppResult<()> {
    let parse = |name: &'static str, value: Option<&str>| {
        value
            .map(|value| {
                crate::timestamps::parse(value).map_err(|_| {
                    AppError::new(
                        StatusCode::BAD_REQUEST,
                        "invalid_time_filter",
                        format!("{name} must be an RFC 3339 timestamp"),
                    )
                    .with_param(name)
                })
            })
            .transpose()
    };
    let time_from = parse("time_from", query.time_from.as_deref())?;
    let time_to = parse("time_to", query.time_to.as_deref())?;
    if time_from.zip(time_to).is_some_and(|(from, to)| from >= to) {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_time_filter",
            "time_from must be earlier than time_to",
        )
        .with_param("time_from"));
    }
    Ok(())
}

/// Validate search conditions and parse the page cursor before reading any rows.
pub fn pagination(query: &RequestLogsQuery) -> AppResult<(i64, i64, Option<RequestLogCursor>)> {
    validate_request_log_time_filters(query)?;
    if query
        .search
        .as_deref()
        .is_some_and(|text| text.len() > 2048 || text.split_whitespace().count() > 8)
    {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_log_search",
            "Use up to eight search terms.",
        )
        .with_param("search"));
    }
    query.exact.validate().map_err(|field| {
        AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_log_search",
            "Invalid log search condition.",
        )
        .with_param(field)
    })?;
    let limit = query.limit.clamp(1, 200);
    let offset = query.offset.max(0);
    if (query.cursor.is_some() && query.view != RequestLogView::Page)
        || (query.view != RequestLogView::Full && offset != 0)
    {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_log_pagination",
            "Use a cursor with the page view and an offset with the full view.",
        ));
    }
    let cursor = query
        .cursor
        .as_deref()
        .map(serde_json::from_str::<RequestLogCursor>)
        .transpose()
        .map_err(|_| {
            AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_log_cursor",
                "Invalid request log cursor.",
            )
            .with_param("cursor")
        })?;
    Ok((limit, offset, cursor))
}
