//! API key payloads and policy validation shared by both consoles.
use crate::capture::{RequestCaptureMode, RequestCaptureRetention};
use crate::error::{AppError, AppResult};
use crate::exact_decimal::Multiplier;
use crate::media::MediaPolicy;
use crate::monoize_routing::ResponsesWsMode;
use crate::monoize_routing::redirects::ModelRedirectRule;
use crate::transforms::TransformRuleConfig;
use crate::urp::{capabilities::ScopedCapabilityOverride, compat::wire::DownstreamWireOptions};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, net::IpAddr};

/// Routing group selection mode for an API key.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApiKeyGroupRoutingMode {
    /// Route across all permitted groups in global `sort_order`.
    #[default]
    Auto,
    /// Route across all permitted groups from lowest `billing_ratio` to highest.
    LowestPrice,
    /// Route only across `group_ids` intersected with current user permissions.
    Custom,
}

impl ApiKeyGroupRoutingMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::LowestPrice => "lowest_price",
            Self::Custom => "custom",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "auto" => Some(Self::Auto),
            "lowest_price" => Some(Self::LowestPrice),
            "custom" => Some(Self::Custom),
            _ => None,
        }
    }
}

fn default_true() -> bool {
    true
}

/// Input for creating a new API key with extended fields
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateApiKeyInput {
    pub name: String,
    pub expires_in_days: Option<i64>,
    #[serde(default)]
    pub sub_account_enabled: bool,
    #[serde(default)]
    pub sub_account_balance_nano_usd: Option<String>,
    #[serde(default)]
    pub model_limits: Vec<String>,
    #[serde(default)]
    pub ip_whitelist: Vec<String>,
    #[serde(default)]
    pub group_routing_mode: ApiKeyGroupRoutingMode,
    #[serde(default)]
    pub group_ids: Vec<String>,
    #[serde(default)]
    pub max_multiplier: Option<Multiplier>,
    #[serde(default)]
    pub transforms: Vec<TransformRuleConfig>,
    #[serde(default)]
    pub media_policy: MediaPolicy,
    #[serde(default)]
    pub downstream_wire: DownstreamWireOptions,
    #[serde(default)]
    pub capability_overrides: Vec<ScopedCapabilityOverride>,
    #[serde(default)]
    pub model_redirects: Vec<ModelRedirectRule>,
    #[serde(default = "default_true")]
    pub reasoning_envelope_enabled: bool,
    #[serde(default)]
    pub request_capture_mode: RequestCaptureMode,
    #[serde(default)]
    pub request_capture_retention: RequestCaptureRetention,
    #[serde(default)]
    pub responses_ws_mode: ResponsesWsMode,
}

/// Input for updating an existing API key
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateApiKeyInput {
    pub name: Option<String>,
    pub enabled: Option<bool>,
    pub sub_account_enabled: Option<bool>,
    pub sub_account_balance_nano_usd: Option<String>,
    /// Compare-and-set guard for `sub_account_balance_nano_usd`.
    pub expected_sub_account_balance_nano_usd: Option<String>,
    pub model_limits: Option<Vec<String>>,
    pub ip_whitelist: Option<Vec<String>>,
    pub group_routing_mode: Option<ApiKeyGroupRoutingMode>,
    pub group_ids: Option<Vec<String>>,
    #[serde(
        default,
        deserialize_with = "crate::monoize_routing::deserialize_nullable_override"
    )]
    pub max_multiplier: Option<Option<Multiplier>>,
    pub transforms: Option<Vec<TransformRuleConfig>>,
    #[serde(default)]
    pub media_policy: Option<MediaPolicy>,
    #[serde(default)]
    pub downstream_wire: Option<DownstreamWireOptions>,
    #[serde(default)]
    pub capability_overrides: Option<Vec<ScopedCapabilityOverride>>,
    pub model_redirects: Option<Vec<ModelRedirectRule>>,
    pub reasoning_envelope_enabled: Option<bool>,
    pub request_capture_mode: Option<RequestCaptureMode>,
    pub request_capture_retention: Option<RequestCaptureRetention>,
    pub responses_ws_mode: Option<ResponsesWsMode>,
    /// `Some(None)` clears the expiry; `Some(Some(rfc3339))` sets it.
    #[serde(
        default,
        deserialize_with = "crate::monoize_routing::deserialize_nullable_override"
    )]
    pub expires_at: Option<Option<String>>,
}

/// Request to create a console key.
pub type CreateApiKeyRequest = CreateApiKeyInput;

/// Newly issued key, including its secret.
#[derive(Debug, Serialize)]
pub struct ApiKeyCreatedResponse {
    pub id: String,
    pub name: String,
    pub key: String,
    pub key_prefix: String,
    pub created_at: String,
    pub expires_at: Option<String>,
    pub sub_account_enabled: bool,
    pub sub_account_balance_nano_usd: String,
    pub sub_account_balance_usd: String,
    pub model_limits: Vec<String>,
    pub ip_whitelist: Vec<String>,
    pub group_routing_mode: ApiKeyGroupRoutingMode,
    pub group_ids: Vec<String>,
    pub max_multiplier: Option<Multiplier>,
    pub transforms: Vec<TransformRuleConfig>,
    #[serde(default)]
    pub media_policy: MediaPolicy,
    #[serde(default)]
    pub downstream_wire: DownstreamWireOptions,
    #[serde(default)]
    pub capability_overrides: Vec<ScopedCapabilityOverride>,
    pub model_redirects: Vec<ModelRedirectRule>,
    pub reasoning_envelope_enabled: bool,
    pub request_capture_mode: RequestCaptureMode,
    pub request_capture_retention: RequestCaptureRetention,
    pub responses_ws_mode: ResponsesWsMode,
}

/// A key as listed in the console.
#[derive(Debug, Serialize)]
pub struct ApiKeyResponse {
    #[serde(flatten)]
    pub key_data: ApiKeyCreatedResponse,
    pub last_used_at: Option<String>,
    pub enabled: bool,
    /// Name of the variable supplying a local key, never its contents.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_env: Option<String>,
}

/// Partial update of a console key.
pub type UpdateApiKeyRequest = UpdateApiKeyInput;

/// Selected keys to remove in one operation.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatchDeleteApiKeysRequest {
    pub ids: Vec<String>,
}

impl CreateApiKeyInput {
    /// An omitted lifetime means no expiry, not zero days.
    pub fn validate_expiry(&self) -> AppResult<()> {
        if self.expires_in_days.is_some_and(|days| days < 1) {
            return Err(AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "expires_in_days must be an integer >= 1",
            )
            .with_param("expires_in_days"));
        }
        Ok(())
    }
}

impl BatchDeleteApiKeysRequest {
    /// Bound a batch before filtering duplicates and unknown IDs.
    pub fn validate(&self) -> AppResult<()> {
        let limit = crate::runtime_settings::current().api_key_batch_delete_max_ids;
        if self.ids.len() > limit {
            return Err(AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                format!("batch delete accepts at most {limit} ids"),
            ));
        }
        Ok(())
    }
}

/// Validate and canonicalize IPs and CIDR networks for key management.
pub fn canonicalize_ip_whitelist(entries: &[String]) -> Result<Vec<String>, String> {
    let mut canonical = BTreeSet::new();
    for entry in entries {
        let value = entry.trim();
        if value.is_empty() {
            return Err("ip_whitelist entries must not be empty".to_string());
        }
        let normalized = if let Ok(ip) = value.parse::<IpAddr>() {
            ip.to_string()
        } else if let Ok(network) = value.parse::<ipnet::IpNet>() {
            network.to_string()
        } else {
            return Err(format!("invalid ip_whitelist entry: {value}"));
        };
        canonical.insert(normalized);
    }
    Ok(canonical.into_iter().collect())
}

/// Keys can change the reply but not upstream capabilities or input media handling.
pub fn validate_api_key_policies(
    media: Option<&MediaPolicy>,
    caps: &[ScopedCapabilityOverride],
) -> Result<(), String> {
    if !caps.is_empty() {
        return Err("upstream capability overrides are not allowed on API keys".into());
    }
    if media.is_some_and(MediaPolicy::has_input_rules) {
        return Err(
            "input media policies are only configurable on global settings or providers".into(),
        );
    }
    Ok(())
}
