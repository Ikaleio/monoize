pub use crate::config::ProviderType as MonoizeProviderType;
use crate::egress::{Egress, IpVersion};
use crate::media::MediaPolicy;
use crate::transforms::TransformRuleConfig;
use crate::urp::{
    ChatDialect,
    capabilities::{CapabilityPatch, ScopedCapabilityOverride},
    compat::wire::DownstreamWireOptions,
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

pub fn deserialize_nullable_override<'de, D, T>(
    deserializer: D,
) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResponsesDialect {
    #[default]
    Standard,
    Codex,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResponsesTransport {
    #[default]
    Follow,
    PreferWs,
    Http,
}

/// How a Channel handles downstream Responses WebSocket turns that carry a `stream_id`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResponsesNamedStreams {
    /// Run named turns on anonymous upstream lanes and restore the client `stream_id` downstream.
    #[default]
    Anonymize,
    /// Forward the client `stream_id` verbatim over a dedicated upstream WebSocket.
    Preserve,
    /// Exclude this Channel from named-stream turns.
    Reject,
}

/// Native token-counting endpoint exposed alongside Responses on the same origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CountTokensProtocol {
    Messages,
    Gemini,
}

/// The Responses policy for one API selection. A model override replaces the entire policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ResponsesOptions {
    pub dialect: ResponsesDialect,
    pub transport: ResponsesTransport,
    pub multiplex: Option<bool>,
    #[serde(default = "ResponsesOptions::default_max_named_streams")]
    pub max_named_streams: u8,
    #[serde(default = "ResponsesOptions::default_max_active_streams")]
    pub max_active_streams: u8,
    pub continuation: Option<bool>,
    pub fork: Option<bool>,
    pub auto_prefix: bool,
    /// Minimum number of warm WebSocket connections. Zero disables prewarming.
    pub min_warm_connections: u16,
    pub named_streams: ResponsesNamedStreams,
    /// HTTP turns with `store: true` continue from a response the upstream
    /// stored, and send only the input after it.
    pub store_continuation: bool,
    /// How long the upstream keeps a stored response. `None` means 30 days.
    pub store_ttl_seconds: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count_tokens_via: Option<CountTokensProtocol>,
}

impl Default for ResponsesOptions {
    fn default() -> Self {
        Self {
            dialect: ResponsesDialect::default(),
            transport: ResponsesTransport::default(),
            multiplex: None,
            max_named_streams: Self::default_max_named_streams(),
            max_active_streams: Self::default_max_active_streams(),
            continuation: None,
            fork: None,
            auto_prefix: false,
            min_warm_connections: 0,
            named_streams: ResponsesNamedStreams::default(),
            store_continuation: false,
            store_ttl_seconds: None,
            count_tokens_via: None,
        }
    }
}

impl ResponsesOptions {
    const fn default_max_named_streams() -> u8 {
        32
    }

    const fn default_max_active_streams() -> u8 {
        16
    }

    pub const DEFAULT_STORE_TTL_SECONDS: u32 = 30 * 24 * 60 * 60;
    pub const MAX_STORE_TTL_SECONDS: u32 = 365 * 24 * 60 * 60;

    /// Whether a new turn leaves the response that it continues open to others.
    /// Only a Standard upstream with named streams can do that.
    pub fn forks(&self) -> bool {
        self.fork != Some(false)
            && self.multiplex == Some(true)
            && self.continuation != Some(false)
            && self.dialect == ResponsesDialect::Standard
    }

    pub fn store_ttl(&self) -> std::time::Duration {
        std::time::Duration::from_secs(
            self.store_ttl_seconds
                .unwrap_or(Self::DEFAULT_STORE_TTL_SECONDS)
                .into(),
        )
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AffinityFailbackMode {
    #[default]
    Sticky,
    PreferHigherPriority,
}

impl AffinityFailbackMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sticky => "sticky",
            Self::PreferHigherPriority => "prefer_higher_priority",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "sticky" => Some(Self::Sticky),
            "prefer_higher_priority" => Some(Self::PreferHigherPriority),
            _ => None,
        }
    }
}

/// When the gateway stops an answer whose client has left.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisconnectMode {
    /// Once the upstream has counted all that it sent. Without such a count, at the end.
    #[default]
    Exact,
    /// Once the upstream has counted the input. The output is then an estimate.
    Balanced,
    /// At once. All that the upstream has not counted is an estimate.
    Immediate,
}

impl DisconnectMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Balanced => "balanced",
            Self::Immediate => "immediate",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "exact" => Some(Self::Exact),
            "balanced" => Some(Self::Balanced),
            "immediate" => Some(Self::Immediate),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChannelModelOverride {
    /// Case-sensitive glob on the requested logical model. None matches every model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_type: Option<MonoizeProviderType>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_dialect: Option<ChatDialect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub responses: Option<ResponsesOptions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<CapabilityPatch>,
}

impl ChannelModelOverride {
    /// The last matching rule with an API selection also owns its transport options.
    pub fn effective_api_type(
        rules: &[Self],
        model: &str,
    ) -> Option<(
        MonoizeProviderType,
        Option<ChatDialect>,
        Option<ResponsesOptions>,
    )> {
        rules.iter().rev().find_map(|entry| {
            entry
                .api_type
                .filter(|_| entry.matches(model))
                .map(|api_type| (api_type, entry.chat_dialect, entry.responses))
        })
    }

    fn matches(&self, model: &str) -> bool {
        self.pattern
            .as_deref()
            .is_none_or(|pattern| crate::glob::case_sensitive_glob_match(pattern, model))
    }
}

fn serialize_sorted_models<S: serde::Serializer>(
    models: &HashMap<String, MonoizeModelEntry>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeMap;
    let mut entries: Vec<_> = models.iter().collect();
    entries.sort_unstable_by(|left, right| left.0.cmp(right.0));
    let mut map = serializer.serialize_map(Some(entries.len()))?;
    for (key, value) in entries {
        map.serialize_entry(key, value)?;
    }
    map.end()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonoizeModelEntry {
    pub redirect: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonoizeChannel {
    pub id: String,
    pub name: String,
    pub provider_type: MonoizeProviderType,
    pub base_url: String,
    #[serde(skip_serializing)]
    pub api_key: String,
    #[serde(default = "default_channel_weight")]
    pub weight: i32,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub passive_failure_count_threshold_override: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub passive_cooldown_seconds_override: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub passive_window_seconds_override: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub passive_rate_limit_cooldown_seconds_override: Option<u64>,
    /// CM-READ-1: serialized in ascending key order so API reads are stable.
    #[serde(default, serialize_with = "serialize_sorted_models")]
    pub models: HashMap<String, MonoizeModelEntry>,
    /// Ordered glob patterns (`*` / `?`) evaluated when `models` has no exact match.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wildcard_models: Vec<(String, MonoizeModelEntry)>,
    /// When true, forwards the downstream caller's credential (`AuthResult::passthrough_api_key`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub forward_client_key: bool,
    pub honor_rate_limit_override: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_probe_interval_seconds_override: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_probe_success_threshold_override: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_probe_model_override: Option<String>,
    pub active_probe_stream_override: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub affinity_enabled_override: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub affinity_idle_ttl_seconds_override: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub affinity_failback_mode_override: Option<AffinityFailbackMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub affinity_failback_delay_seconds_override: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ip_version: Option<IpVersion>,
    /// CP-INV-15: static headers injected into every upstream request for this Channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra_headers: Option<BTreeMap<String, String>>,
    /// CM-AFF-0: explicit override for URL-based automatic session affinity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_affinity_auto: Option<bool>,
    /// WS2e: null = unknown, true = prefer WS, false = HTTP only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub websocket_supported: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub responses: Option<ResponsesOptions>,
    /// CP-INV-16: present exactly on `chat_completion` Channels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_dialect: Option<ChatDialect>,
    #[serde(default)]
    pub model_overrides: Vec<ChannelModelOverride>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub _healthy: Option<bool>,
    pub _last_success_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub _health_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub _unhealthy_models: Option<Vec<String>>,
    pub _next_recovery_at: Option<String>,
}

impl MonoizeChannel {
    pub fn egress(&self) -> Egress {
        Egress::new(self.proxy_url.as_deref(), self.ip_version)
    }

    /// Exact `models` match first (`O(1)`), falling back to ordered `wildcard_models`.
    pub fn resolve_model_entry(&self, model: &str) -> Option<&MonoizeModelEntry> {
        if let Some(exact) = self.models.get(model) {
            return Some(exact);
        }
        self.wildcard_models
            .iter()
            .find(|(pattern, _)| crate::glob::case_sensitive_glob_match(pattern, model))
            .map(|(_, entry)| entry)
    }

    pub fn has_any_models(&self) -> bool {
        !self.models.is_empty() || !self.wildcard_models.is_empty()
    }

    /// Resolve the last matching API selection and its own options, or the Channel's selection.
    pub fn effective_api_type(
        &self,
        model: &str,
    ) -> (MonoizeProviderType, Option<ChatDialect>, ResponsesOptions) {
        let (api_type, chat_dialect, responses) = ChannelModelOverride::effective_api_type(
            &self.model_overrides,
            model,
        )
        .unwrap_or((self.provider_type, self.chat_dialect, self.responses));
        let responses = if api_type == MonoizeProviderType::Responses {
            responses.unwrap_or_default()
        } else {
            ResponsesOptions::default()
        };
        (api_type, chat_dialect, responses)
    }

    /// Merge matching capability entries without copying lists that are overwritten.
    pub(crate) fn model_capability_patch(&self, model: &str) -> Option<CapabilityPatch> {
        let mut merged: Option<CapabilityPatch> = None;
        for entry in self.model_overrides.iter().rev() {
            if let Some(patch) = &entry.capabilities
                && entry.matches(model)
            {
                match &mut merged {
                    Some(merged) => merged.fill_missing_from(patch),
                    None => merged = Some(patch.clone()),
                }
            }
        }
        merged
    }
}

/// Exceptions from what a provider gets of the members that URP does not represent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Forwarding {
    /// Top-level members that go out although another vendor defined them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub allowed: Vec<String>,
    /// Members by path, such as `provider.order`, that never go out.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub blocked: Vec<String>,
    /// Lets the provider answer with another model that the client names.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub fallback: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonoizeProvider {
    pub id: String,
    pub name: String,
    pub channels: Vec<MonoizeChannel>,
    pub max_retries: i32,
    pub channel_max_retries: i32,
    pub channel_retry_interval_ms: i32,
    pub circuit_breaker_enabled: bool,
    pub per_model_circuit_break: bool,
    #[serde(default)]
    pub transforms: Vec<TransformRuleConfig>,
    #[serde(default)]
    pub media_policy: MediaPolicy,
    #[serde(default)]
    pub downstream_wire: DownstreamWireOptions,
    #[serde(default)]
    pub capability_overrides: Vec<ScopedCapabilityOverride>,
    pub honor_rate_limit_override: Option<bool>,
    pub active_probe_interval_seconds_override: Option<u64>,
    pub active_probe_success_threshold_override: Option<u32>,
    pub active_probe_model_override: Option<String>,
    pub active_probe_stream_override: Option<bool>,
    pub request_timeout_ms_override: Option<u64>,
    #[serde(default)]
    pub forwarding: Forwarding,
    #[serde(default)]
    pub group_ids: Vec<String>,
    /// MP-D11/MP-D12 (`model-pricing.spec.md`): NULL inherits the global setting.
    pub allow_free_when_unpriced_override: Option<bool>,
    pub allow_free_when_missing_usage_override: Option<bool>,
    pub enabled: bool,
    pub priority: i32,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateMonoizeChannelInput {
    pub id: Option<String>,
    pub name: String,
    pub provider_type: MonoizeProviderType,
    pub base_url: String,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default = "default_channel_weight")]
    pub weight: i32,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub passive_failure_count_threshold_override: Option<u32>,
    #[serde(default)]
    pub passive_cooldown_seconds_override: Option<u64>,
    #[serde(default)]
    pub passive_window_seconds_override: Option<u64>,
    #[serde(default)]
    pub passive_rate_limit_cooldown_seconds_override: Option<u64>,
    #[serde(default)]
    pub models: HashMap<String, MonoizeModelEntry>,
    pub honor_rate_limit_override: Option<bool>,
    pub active_probe_interval_seconds_override: Option<u64>,
    pub active_probe_success_threshold_override: Option<u32>,
    pub active_probe_model_override: Option<String>,
    pub active_probe_stream_override: Option<bool>,
    #[serde(default)]
    pub affinity_enabled_override: Option<bool>,
    #[serde(default)]
    pub affinity_idle_ttl_seconds_override: Option<u64>,
    #[serde(default)]
    pub affinity_failback_mode_override: Option<AffinityFailbackMode>,
    #[serde(default)]
    pub affinity_failback_delay_seconds_override: Option<u64>,
    /// CP-INV-14: None/empty = follow-global; Some(url) = custom http(s) egress proxy.
    #[serde(default)]
    pub proxy_url: Option<String>,
    /// None = whichever the system prefers.
    #[serde(default)]
    pub ip_version: Option<IpVersion>,
    /// CP-INV-15: static upstream headers; None/empty map = none.
    #[serde(default)]
    pub extra_headers: Option<BTreeMap<String, String>>,
    /// CM-AFF-2: enable derived per-request session affinity.
    #[serde(default)]
    pub session_affinity_auto: Option<bool>,
    /// WS2e: explicit Responses upstream WebSocket memory.
    #[serde(default)]
    pub websocket_supported: Option<bool>,
    /// Omission preserves an existing Responses Channel's policy. Null resets it.
    #[serde(default, deserialize_with = "deserialize_nullable_override")]
    pub responses: Option<Option<ResponsesOptions>>,
    /// CP-INV-16a: kept as raw text so an unknown value reports through `param`.
    #[serde(default)]
    pub chat_dialect: Option<String>,
    /// Absent/null preserves existing overrides on update and defaults to empty on create.
    #[serde(default)]
    pub model_overrides: Option<Vec<ChannelModelOverride>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateMonoizeProviderInput {
    pub name: String,
    pub channels: Vec<CreateMonoizeChannelInput>,
    #[serde(default)]
    pub media_policy: MediaPolicy,
    #[serde(default)]
    pub downstream_wire: DownstreamWireOptions,
    #[serde(default)]
    pub capability_overrides: Vec<ScopedCapabilityOverride>,
    #[serde(default = "default_max_retries")]
    pub max_retries: i32,
    #[serde(default)]
    pub channel_max_retries: i32,
    #[serde(default)]
    pub channel_retry_interval_ms: i32,
    #[serde(default = "default_enabled")]
    pub circuit_breaker_enabled: bool,
    #[serde(default)]
    pub per_model_circuit_break: bool,
    #[serde(default)]
    pub transforms: Vec<TransformRuleConfig>,
    pub honor_rate_limit_override: Option<bool>,
    pub active_probe_interval_seconds_override: Option<u64>,
    pub active_probe_success_threshold_override: Option<u32>,
    pub active_probe_model_override: Option<String>,
    pub active_probe_stream_override: Option<bool>,
    pub request_timeout_ms_override: Option<u64>,
    #[serde(default)]
    pub forwarding: Forwarding,
    #[serde(default)]
    pub group_ids: Vec<String>,
    #[serde(default)]
    pub allow_free_when_unpriced_override: Option<bool>,
    #[serde(default)]
    pub allow_free_when_missing_usage_override: Option<bool>,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    pub priority: Option<i32>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateMonoizeProviderInput {
    pub expected_updated_at: Option<Timestamp>,
    pub name: Option<String>,
    pub channels: Option<Vec<CreateMonoizeChannelInput>>,
    pub max_retries: Option<i32>,
    pub channel_max_retries: Option<i32>,
    pub channel_retry_interval_ms: Option<i32>,
    pub circuit_breaker_enabled: Option<bool>,
    pub per_model_circuit_break: Option<bool>,
    pub transforms: Option<Vec<TransformRuleConfig>>,
    #[serde(default)]
    pub media_policy: Option<MediaPolicy>,
    #[serde(default)]
    pub downstream_wire: Option<DownstreamWireOptions>,
    #[serde(default)]
    pub capability_overrides: Option<Vec<ScopedCapabilityOverride>>,
    #[serde(default, deserialize_with = "deserialize_nullable_override")]
    pub honor_rate_limit_override: Option<Option<bool>>,
    #[serde(default, deserialize_with = "deserialize_nullable_override")]
    pub active_probe_interval_seconds_override: Option<Option<u64>>,
    #[serde(default, deserialize_with = "deserialize_nullable_override")]
    pub active_probe_success_threshold_override: Option<Option<u32>>,
    #[serde(default, deserialize_with = "deserialize_nullable_override")]
    pub active_probe_model_override: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_nullable_override")]
    pub active_probe_stream_override: Option<Option<bool>>,
    #[serde(default, deserialize_with = "deserialize_nullable_override")]
    pub request_timeout_ms_override: Option<Option<u64>>,
    pub forwarding: Option<Forwarding>,
    pub group_ids: Option<Vec<String>>,
    #[serde(default, deserialize_with = "deserialize_nullable_override")]
    pub allow_free_when_unpriced_override: Option<Option<bool>>,
    #[serde(default, deserialize_with = "deserialize_nullable_override")]
    pub allow_free_when_missing_usage_override: Option<Option<bool>>,
    pub enabled: Option<bool>,
    pub priority: Option<i32>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReorderProvidersInput {
    pub provider_ids: Vec<String>,
    pub expected_updated_at: Option<HashMap<String, Timestamp>>,
}

fn default_enabled() -> bool {
    true
}

fn default_max_retries() -> i32 {
    -1
}

fn default_channel_weight() -> i32 {
    1
}
