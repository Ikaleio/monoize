use super::types::{AffinityFailbackMode, DisconnectMode, MonoizeChannel, MonoizeProvider};
use crate::media::MediaPolicy;
use crate::transforms::TransformRuleConfig;
use crate::urp::{
    capabilities::ScopedCapabilityOverride, compat::ProtocolToolRules,
    compat::wire::DownstreamWireOptions, reasoning::ReasoningBudgetTiers,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonoizeRuntimeConfig {
    pub request_timeout_ms: u64,
    pub stream_idle_timeout_ms: u64,
    #[serde(default)]
    pub disconnect_mode: DisconnectMode,
    pub passive_failure_count_threshold: u32,
    pub passive_cooldown_seconds: u64,
    pub passive_window_seconds: u64,
    pub passive_rate_limit_cooldown_seconds: u64,
    pub honor_rate_limit: bool,
    #[serde(skip)]
    pub failure_classification_rules: crate::monoize_routing::failures::CompiledFailureRules,
    pub active_interval_seconds: u64,
    pub active_success_threshold: u32,
    pub active_probe_model: Option<String>,
    pub active_probe_stream: bool,
    pub global_transforms: Vec<TransformRuleConfig>,
    #[serde(default)]
    pub global_media_policy: MediaPolicy,
    #[serde(default)]
    pub global_downstream_wire: DownstreamWireOptions,
    #[serde(default)]
    pub global_capability_overrides: Vec<ScopedCapabilityOverride>,
    pub global_model_redirects: Vec<crate::monoize_routing::redirects::ModelRedirectRule>,
    #[serde(skip)]
    pub compiled_global_model_redirects:
        Vec<crate::monoize_routing::redirects::CompiledModelRedirectRule>,
    pub reasoning_suffix_map: HashMap<String, String>,
    pub codex_model_ids: Vec<String>,
    /// MP-F1 (`model-pricing.spec.md`): global free-settlement flags. Provider
    /// overrides take precedence at attempt preflight.
    pub allow_free_when_unpriced: bool,
    pub allow_free_when_missing_usage: bool,
    #[serde(default)]
    pub protocol_tool_rules: ProtocolToolRules,
    #[serde(default)]
    pub reasoning_budget_tiers: ReasoningBudgetTiers,
    pub request_capture_enabled: bool,
    pub request_capture_max_total_bytes: u64,
    pub mask_sensitive_info: bool,
    #[serde(skip)]
    pub ssrf_policy: crate::ssrf::SsrfPolicy,
    pub affinity_enabled: bool,
    pub affinity_idle_ttl_seconds: u64,
    pub affinity_failback_mode: AffinityFailbackMode,
    pub affinity_failback_delay_seconds: u64,
}

impl Default for MonoizeRuntimeConfig {
    fn default() -> Self {
        Self {
            request_timeout_ms: 30_000,
            stream_idle_timeout_ms: DEFAULT_STREAM_IDLE_TIMEOUT_MS,
            disconnect_mode: DisconnectMode::Exact,
            passive_failure_count_threshold: 3,
            passive_cooldown_seconds: 60,
            passive_window_seconds: 30,
            passive_rate_limit_cooldown_seconds: 15,
            honor_rate_limit: false,
            failure_classification_rules:
                crate::monoize_routing::failures::CompiledFailureRules::default(),
            active_interval_seconds: 30,
            active_success_threshold: 1,
            active_probe_model: None,
            active_probe_stream: true,
            global_transforms: Vec::new(),
            global_media_policy: MediaPolicy::default(),
            global_downstream_wire: DownstreamWireOptions::default(),
            global_capability_overrides: Vec::new(),
            global_model_redirects: Vec::new(),
            compiled_global_model_redirects: Vec::new(),
            reasoning_suffix_map: default_reasoning_suffix_map(),
            codex_model_ids: Vec::new(),
            allow_free_when_unpriced: false,
            allow_free_when_missing_usage: false,
            protocol_tool_rules: ProtocolToolRules::default(),
            reasoning_budget_tiers: ReasoningBudgetTiers::default(),
            request_capture_enabled: false,
            request_capture_max_total_bytes:
                crate::capture::DEFAULT_REQUEST_CAPTURE_MAX_TOTAL_BYTES,
            mask_sensitive_info: true,
            ssrf_policy: crate::ssrf::SsrfPolicy::default(),
            affinity_enabled: true,
            affinity_idle_ttl_seconds: 30 * 60,
            affinity_failback_mode: AffinityFailbackMode::Sticky,
            affinity_failback_delay_seconds: 5 * 60,
        }
    }
}

impl MonoizeRuntimeConfig {
    pub(crate) fn responses_ws_changed(&self, next: &Self) -> bool {
        self.request_timeout_ms != next.request_timeout_ms
            || self.global_media_policy != next.global_media_policy
            || self.global_downstream_wire != next.global_downstream_wire
            || self.global_capability_overrides != next.global_capability_overrides
            || crate::upstream_websocket::policy_digest(&self.global_transforms)
                != crate::upstream_websocket::policy_digest(&next.global_transforms)
    }

    pub fn probe_stream(&self, provider: &MonoizeProvider, channel: &MonoizeChannel) -> bool {
        channel
            .active_probe_stream_override
            .or(provider.active_probe_stream_override)
            .unwrap_or(self.active_probe_stream)
    }

    pub fn rate_limit_wait(
        &self,
        provider: &MonoizeProvider,
        channel: &MonoizeChannel,
    ) -> Option<u64> {
        channel
            .honor_rate_limit_override
            .or(provider.honor_rate_limit_override)
            .unwrap_or(self.honor_rate_limit)
            .then(|| {
                channel
                    .passive_rate_limit_cooldown_seconds_override
                    .unwrap_or(self.passive_rate_limit_cooldown_seconds)
                    .max(1)
            })
    }

    pub fn passive_cooldown(&self, channel: &MonoizeChannel) -> u64 {
        channel
            .passive_cooldown_seconds_override
            .unwrap_or(self.passive_cooldown_seconds)
            .max(1)
    }

    pub fn probe_interval(&self, provider: &MonoizeProvider, channel: &MonoizeChannel) -> u64 {
        channel
            .active_probe_interval_seconds_override
            .or(provider.active_probe_interval_seconds_override)
            .unwrap_or(self.active_interval_seconds)
            .max(1)
    }

    pub fn request_timeout(&self, provider: &MonoizeProvider) -> u64 {
        provider
            .request_timeout_ms_override
            .unwrap_or(self.request_timeout_ms)
            .max(1)
    }

    pub fn set_global_model_redirects(
        &mut self,
        rules: Vec<crate::monoize_routing::redirects::ModelRedirectRule>,
    ) -> Result<(), String> {
        let compiled = crate::monoize_routing::redirects::compile_model_redirects(&rules)?;
        self.global_model_redirects = rules;
        self.compiled_global_model_redirects = compiled;
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct ChannelHealthState {
    pub healthy: bool,
    pub last_success_at: Option<i64>,
    pub probe_success_count: u32,
    pub last_probe_at: Option<i64>,
    pub passive_failure_timestamps: VecDeque<i64>,
    pub trip_id: Option<u64>,
    pub trip_time: Option<i64>,
    pub trip_rate_limited: bool,
    pub trip_retry_after_seconds: Option<u16>,
    pub recovery_mode: Option<RecoveryMode>,
    pub next_recovery_at: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryMode {
    Probe,
    Timed,
}

impl RecoveryMode {
    pub fn ordinary_wait(self, probe_interval: u64, passive_cooldown: u64) -> u64 {
        match self {
            Self::Probe => probe_interval,
            Self::Timed => passive_cooldown,
        }
    }
}

pub fn recovery_deadline(now: i64, wait_seconds: u64) -> i64 {
    now.saturating_add(i64::try_from(wait_seconds).unwrap_or(i64::MAX))
}

pub fn recovery_wait(
    ordinary_wait: u64,
    rate_limit_wait: Option<u64>,
    rate_limited: bool,
    retry_after_seconds: Option<u16>,
) -> u64 {
    match rate_limit_wait {
        Some(wait) if rate_limited => wait.max(u64::from(retry_after_seconds.unwrap_or(0))),
        _ => ordinary_wait,
    }
}

/// Compact fixed-size digest of the canonical channel affinity key.
/// Inline `Copy` storage avoids per-entry heap `String` allocations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChannelAffinityKey(pub u128);

#[derive(Debug, Clone)]
pub struct ChannelAffinityBinding {
    pub provider_id: Arc<str>,
    pub channel_id: Arc<str>,
    pub bound_at: i64,
    pub last_used_at: i64,
    pub expires_at: i64,
}

#[derive(Debug, Default)]
pub struct ChannelAffinityCache {
    bindings: HashMap<ChannelAffinityKey, ChannelAffinityBinding>,
    /// Interns provider and channel IDs so long-lived bindings share `Arc<str>`
    /// allocations instead of allocating per binding.
    interned_ids: HashSet<Arc<str>>,
}

impl ChannelAffinityCache {
    pub fn len(&self) -> usize {
        self.bindings.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bindings.is_empty()
    }

    pub fn contains_key(&self, key: &ChannelAffinityKey) -> bool {
        self.bindings.contains_key(key)
    }

    pub fn get(&self, key: &ChannelAffinityKey) -> Option<&ChannelAffinityBinding> {
        self.bindings.get(key)
    }

    pub fn get_mut(&mut self, key: &ChannelAffinityKey) -> Option<&mut ChannelAffinityBinding> {
        self.bindings.get_mut(key)
    }

    pub fn intern_id(&mut self, id: &str) -> Arc<str> {
        if let Some(existing) = self.interned_ids.get(id) {
            return Arc::clone(existing);
        }
        let interned: Arc<str> = Arc::from(id);
        self.interned_ids.insert(Arc::clone(&interned));
        interned
    }

    pub fn insert(
        &mut self,
        key: ChannelAffinityKey,
        binding: ChannelAffinityBinding,
    ) -> Option<ChannelAffinityBinding> {
        self.bindings.insert(key, binding)
    }

    pub fn remove(&mut self, key: &ChannelAffinityKey) -> Option<ChannelAffinityBinding> {
        self.bindings.remove(key)
    }

    pub fn retain<F>(&mut self, f: F)
    where
        F: FnMut(&ChannelAffinityKey, &mut ChannelAffinityBinding) -> bool,
    {
        self.bindings.retain(f);
        self.sweep_interned_ids();
    }

    pub fn clear(&mut self) {
        self.bindings.clear();
        self.bindings.shrink_to_fit();
        self.interned_ids.clear();
        self.interned_ids.shrink_to_fit();
    }

    fn sweep_interned_ids(&mut self) {
        if self.bindings.is_empty() {
            self.interned_ids.clear();
            if self.bindings.capacity() > 256 {
                self.bindings.shrink_to_fit();
            }
            if self.interned_ids.capacity() > 64 {
                self.interned_ids.shrink_to_fit();
            }
            return;
        }
        self.interned_ids.retain(|id| Arc::strong_count(id) > 1);
    }
}

pub fn provider_reorder_max_ids() -> usize {
    crate::runtime_settings::current().provider_reorder_max_ids
}
pub(crate) fn channel_affinity_max_entries() -> usize {
    crate::runtime_settings::current().channel_affinity_max_entries
}
pub(crate) fn channel_affinity_cleanup_interval() -> Duration {
    Duration::from_secs(
        crate::runtime_settings::current().channel_affinity_cleanup_interval_seconds as u64,
    )
}

pub(crate) fn cleanup_channel_affinity(cache: &mut ChannelAffinityCache, now_ts: i64) -> usize {
    let previous_len = cache.len();
    cache.retain(|_, binding| now_ts < binding.expires_at);
    previous_len - cache.len()
}

pub(crate) fn channel_health_max_entries() -> usize {
    crate::runtime_settings::current().channel_health_max_entries
}
pub(crate) fn channel_passive_failure_sample_max_entries() -> usize {
    crate::runtime_settings::current().channel_passive_failure_sample_max_entries
}

pub(crate) fn effective_passive_failure_threshold(resolved_threshold: u32) -> usize {
    effective_passive_failure_threshold_with_limit(
        resolved_threshold,
        channel_passive_failure_sample_max_entries(),
    )
}

fn effective_passive_failure_threshold_with_limit(resolved_threshold: u32, limit: usize) -> usize {
    (resolved_threshold.max(1) as usize).min(limit.max(1))
}

pub fn prepare_channel_health_insert(
    health: &mut HashMap<String, ChannelHealthState>,
    key: &str,
) -> bool {
    prepare_channel_health_insert_with_limit(health, key, channel_health_max_entries())
}

fn prepare_channel_health_insert_with_limit(
    health: &mut HashMap<String, ChannelHealthState>,
    key: &str,
    limit: usize,
) -> bool {
    health.contains_key(key) || health.len() < limit
}

impl Default for ChannelHealthState {
    fn default() -> Self {
        Self {
            healthy: true,
            last_success_at: None,
            probe_success_count: 0,
            last_probe_at: None,
            passive_failure_timestamps: VecDeque::new(),
            trip_id: None,
            trip_time: None,
            trip_rate_limited: false,
            trip_retry_after_seconds: None,
            recovery_mode: None,
            next_recovery_at: None,
        }
    }
}

impl ChannelHealthState {
    pub fn is_unhealthy(&self, now: i64) -> bool {
        !self.healthy
            && match self.recovery_mode {
                Some(RecoveryMode::Probe) => true,
                Some(RecoveryMode::Timed) => {
                    self.next_recovery_at.is_some_and(|deadline| now < deadline)
                }
                None => false,
            }
    }

    pub fn mark_success(&mut self, now: i64) {
        self.healthy = true;
        self.last_success_at = Some(now);
        self.probe_success_count = 0;
        self.last_probe_at = None;
        self.trip_id = None;
        self.trip_time = None;
        self.trip_rate_limited = false;
        self.trip_retry_after_seconds = None;
        self.recovery_mode = None;
        self.next_recovery_at = None;
    }

    pub fn trip(
        &mut self,
        now: i64,
        mode: RecoveryMode,
        ordinary_wait: u64,
        rate_limit_wait: Option<u64>,
        rate_limited: bool,
        retry_after: Option<u16>,
    ) -> u64 {
        let wait = recovery_wait(ordinary_wait, rate_limit_wait, rate_limited, retry_after);
        static NEXT_TRIP_ID: AtomicU64 = AtomicU64::new(1);
        let trip_id = NEXT_TRIP_ID.fetch_add(1, Ordering::Relaxed);
        self.healthy = false;
        self.trip_id = Some(trip_id);
        self.trip_time = Some(now);
        self.trip_rate_limited = rate_limited;
        self.trip_retry_after_seconds = retry_after;
        self.recovery_mode = Some(mode);
        self.next_recovery_at = Some(recovery_deadline(now, wait));
        self.probe_success_count = 0;
        self.last_probe_at = None;
        wait
    }
}

/// Named-stream requirement for downstream Responses WebSocket connections made with a key.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResponsesWsMode {
    /// Route every turn normally; named turns follow each Channel's `named_streams` policy.
    #[default]
    Auto,
    /// Route every turn only to Channels that preserve named streams.
    ForceNamed,
}

impl ResponsesWsMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::ForceNamed => "force_named",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "auto" => Some(Self::Auto),
            "force_named" => Some(Self::ForceNamed),
            _ => None,
        }
    }
}

pub const BUILTIN_REASONING_EFFORT_SUFFIXES: &[(&str, &str)] = &[
    ("-none", "none"),
    ("-minimum", "minimum"),
    ("-minimal", "minimal"),
    ("-low", "low"),
    ("-medium", "medium"),
    ("-high", "high"),
    ("-xhigh", "xhigh"),
    ("-max", "max"),
];

pub fn default_reasoning_suffix_map() -> HashMap<String, String> {
    let mut m = HashMap::new();
    m.insert("-thinking".to_string(), "high".to_string());
    m.insert("-reasoning".to_string(), "high".to_string());
    m.insert("-nothinking".to_string(), "none".to_string());
    m
}

pub const DEFAULT_STREAM_IDLE_TIMEOUT_MS: u64 = 600_000;
