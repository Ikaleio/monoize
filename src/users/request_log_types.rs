use jiff::Timestamp;
use monoize_core::exact_decimal::Multiplier;
use serde_json::Value;
use std::collections::HashMap;

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct RequestLogNameSnapshots {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_name: Option<String>,
}

impl RequestLogNameSnapshots {
    pub fn is_empty(&self) -> bool {
        self.username.is_none()
            && self.api_key_name.is_none()
            && self.provider_name.is_none()
            && self.channel_name.is_none()
    }
}

#[derive(Debug, Clone)]
pub struct InsertRequestLog {
    pub session_ids: Vec<String>,
    pub request_id: Option<String>,
    pub user_id: String,
    pub api_key_id: Option<String>,
    pub model: String,
    pub provider_id: Option<String>,
    pub upstream_model: Option<String>,
    pub upstream_response_model: Option<String>,
    pub channel_id: Option<String>,
    pub names: RequestLogNameSnapshots,
    pub is_stream: bool,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub cache_creation_tokens: Option<u64>,
    pub tool_prompt_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub accepted_prediction_tokens: Option<u64>,
    pub rejected_prediction_tokens: Option<u64>,
    pub provider_multiplier: Option<Multiplier>,
    pub charge_nano_usd: Option<i128>,
    pub status: String,
    pub usage_breakdown_json: Option<Value>,
    pub billing_breakdown_json: Option<Value>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub error_http_status: Option<u16>,
    pub duration_ms: Option<u64>,
    pub ttfb_ms: Option<u64>,
    pub ttft_ms: Option<u64>,
    pub request_ip: Option<String>,
    pub reasoning_effort: Option<String>,
    pub tried_providers_json: Option<Value>,
    pub request_kind: Option<String>,
    pub effective_provider_type: Option<String>,
    pub affinity_hit: Option<bool>,
    pub affinity_key_hash: Option<String>,
    pub affinity_target: Option<String>,
    pub session_affinity_value: Option<String>,
    pub upstream_dispatch: Option<monoize_core::upstream_websocket::UpstreamDispatch>,
    pub arrived_at_once: bool,
    pub created_at: Timestamp,
}

pub use monoize_core::request_log::{
    REQUEST_LOG_STATUS_CLIENT_GONE, REQUEST_LOG_STATUS_ERROR, REQUEST_LOG_STATUS_PENDING,
    REQUEST_LOG_STATUS_SUCCESS, RequestLogAffinity, RequestLogApiKey, RequestLogBilling,
    RequestLogChannel, RequestLogError, RequestLogProvider, RequestLogRow, RequestLogTiming,
    RequestLogTokens, RequestLogUser,
};
impl InsertRequestLog {
    pub fn to_request_log_row(&self) -> RequestLogRow {
        RequestLogRow {
            session_ids: self.session_ids.clone(),
            id: self.request_id.clone().unwrap_or_default(),
            request_id: self.request_id.clone(),
            created_at: crate::timestamps::rfc3339(self.created_at),
            status: self.status.clone(),
            is_stream: self.is_stream,
            model: self.model.clone(),
            upstream_model: self.upstream_model.clone(),
            upstream_response_model: self.upstream_response_model.clone(),
            effective_provider_type: self.effective_provider_type.clone(),
            request_kind: self.request_kind.clone(),
            reasoning_effort: self.reasoning_effort.clone(),
            request_ip: self.request_ip.clone(),
            tried_providers: self.tried_providers_json.clone(),
            session_affinity_value: self.session_affinity_value.clone(),
            upstream_dispatch: self.upstream_dispatch,
            arrived_at_once: self.arrived_at_once,
            // RCV-L3: SSE snapshots are emitted before capture persistence
            // completes, so live rows always report no capture.
            has_capture: Some(false),
            provider: RequestLogProvider {
                id: self.provider_id.clone(),
                name: self.names.provider_name.clone(),
                multiplier: self.provider_multiplier,
            },
            channel: RequestLogChannel {
                id: self.channel_id.clone(),
                name: self.names.channel_name.clone(),
            },
            affinity: RequestLogAffinity {
                hit: self.affinity_hit,
                key_hash: self.affinity_key_hash.clone(),
                target: self.affinity_target.clone(),
            },
            user: Some(RequestLogUser {
                id: self.user_id.clone(),
                username: self.names.username.clone(),
            }),
            api_key: Some(RequestLogApiKey {
                id: self.api_key_id.clone(),
                name: self.names.api_key_name.clone(),
            }),
            tokens: RequestLogTokens {
                input: self.input_tokens.and_then(|v| i64::try_from(v).ok()),
                output: self.output_tokens.and_then(|v| i64::try_from(v).ok()),
                cache_read: self.cache_read_tokens.and_then(|v| i64::try_from(v).ok()),
                cache_creation: self
                    .cache_creation_tokens
                    .and_then(|v| i64::try_from(v).ok()),
                tool_prompt: self.tool_prompt_tokens.and_then(|v| i64::try_from(v).ok()),
                reasoning: self.reasoning_tokens.and_then(|v| i64::try_from(v).ok()),
                accepted_prediction: self
                    .accepted_prediction_tokens
                    .and_then(|v| i64::try_from(v).ok()),
                rejected_prediction: self
                    .rejected_prediction_tokens
                    .and_then(|v| i64::try_from(v).ok()),
            },
            timing: RequestLogTiming::new(
                self.duration_ms.and_then(|v| i64::try_from(v).ok()),
                self.ttfb_ms.and_then(|v| i64::try_from(v).ok()),
                self.ttft_ms.and_then(|v| i64::try_from(v).ok()),
            ),
            billing: Some(RequestLogBilling {
                charge_nano_usd: self.charge_nano_usd.map(|v| v.to_string()),
                breakdown: self.billing_breakdown_json.clone(),
            }),
            usage: self.usage_breakdown_json.clone(),
            error: RequestLogError {
                code: self.error_code.clone(),
                message: self.error_message.clone(),
                http_status: self.error_http_status.map(i64::from),
            },
        }
    }
}

pub struct AnalyticsModelBucketRow {
    pub bucket_idx: i64,
    pub model: String,
    pub cost_nano: i128,
    pub call_count: i64,
    pub token_count: i64,
    pub input_tokens: i64,
    pub cache_read_tokens: i64,
}

pub struct AnalyticsProviderBucketRow {
    pub bucket_idx: i64,
    pub provider_label: String,
    pub call_count: i64,
}

pub struct DashboardAnalyticsRaw {
    pub model_buckets: Vec<AnalyticsModelBucketRow>,
    pub provider_buckets: Vec<AnalyticsProviderBucketRow>,
    pub total_cost_nano_usd: i128,
    pub total_calls: i64,
    pub today_cost_nano_usd: i128,
    pub today_calls: i64,
}

pub struct PerformanceCellRow {
    pub provider_id: Option<String>,
    pub model: String,
    pub hour_idx: i64,
    pub finished_count: i64,
    pub success_count: i64,
    pub ttft_sum_ms: f64,
    pub ttft_count: i64,
    pub tps_sum: f64,
    pub tps_count: i64,
}

#[derive(Debug, Clone)]
pub struct UserTodayUsage {
    pub user_id: String,
    pub today_calls: i64,
    pub today_cost_nano_usd: i128,
}

#[derive(Debug, Clone)]
pub struct UserUsageRankingRow {
    pub user_id: String,
    pub username: Option<String>,
    pub call_count: i64,
    pub cost_nano_usd: i128,
}

#[derive(Debug, Clone)]
pub struct ChannelWindowUsage {
    pub channel_id: String,
    pub window_calls: i64,
    pub window_cost_nano_usd: i128,
}

#[derive(Debug, Clone)]
pub struct AdminSpendSnapshot {
    pub time_from_rfc: String,
    pub time_to_rfc: String,
    pub window_calls: i64,
    pub window_cost_nano_usd: i128,
    pub users_ranking: Vec<UserUsageRankingRow>,
    pub channels: HashMap<String, ChannelWindowUsage>,
}

pub use monoize_core::monoize_routing::console::{LIVE_USAGE_WINDOW_SECONDS, ProviderLiveUsage};
/// Rolling 60-second per-user request-log aggregate
/// (`user-live-usage.spec.md` LU-6).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UserLiveUsage {
    pub rpm: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
}
