use super::*;

#[derive(Debug, Clone)]
pub struct RuntimeConfig {
    pub listen: String,
    pub metrics_path: String,
    pub database_dsn: String,
    pub request_log_spool_dir: Option<std::path::PathBuf>,
    pub node: NodeSettings,
    /// The name of this node, under which the database keeps its runtime settings.
    pub node_id: String,
}

impl RuntimeConfig {
    /// Errors carry `(error_code, detail)` and stop startup per PRP1/PRP7/PX2.
    pub fn from_env() -> Result<Self, (&'static str, String)> {
        let listen = std::env::var("MONOIZE_LISTEN")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| "0.0.0.0:8080".to_string());
        let database_dsn = resolve_database_dsn();
        let metrics_path = "/metrics".to_owned();
        let node = NodeSettings::primary_default();
        Ok(Self {
            listen,
            metrics_path,
            database_dsn,
            request_log_spool_dir: None,
            node_id: String::new(),
            node,
        })
    }

    /// Programmatic construction with default primary-node settings.
    pub fn with_defaults(listen: &str, metrics_path: &str, database_dsn: String) -> Self {
        Self {
            listen: listen.to_string(),
            metrics_path: metrics_path.to_string(),
            database_dsn,
            request_log_spool_dir: None,
            node_id: String::new(),
            node: NodeSettings::primary_default(),
        }
    }
}

fn resolve_database_dsn() -> String {
    std::env::var("MONOIZE_DATABASE_DSN")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| {
            std::env::var("DATABASE_URL")
                .ok()
                .filter(|v| !v.trim().is_empty())
        })
        .unwrap_or_else(|| "sqlite://./data/monoize.db".to_string())
}

/// Shared construction logic for the settings-derived runtime snapshot (E3): the
/// primary publishes it after mutations and the replica rebuilds it on epoch change.
pub(crate) fn runtime_config_from_settings(
    settings_snapshot: &crate::settings::SystemSettings,
) -> (MonoizeRuntimeConfig, host::PricingPolicy) {
    let mut runtime = MonoizeRuntimeConfig {
        passive_failure_count_threshold: settings_snapshot.monoize_passive_failure_threshold.max(1),
        passive_cooldown_seconds: settings_snapshot.monoize_passive_cooldown_seconds.max(1),
        passive_window_seconds: settings_snapshot.monoize_passive_window_seconds.max(1),
        passive_rate_limit_cooldown_seconds: settings_snapshot
            .monoize_passive_rate_limit_cooldown_seconds
            .max(1),
        honor_rate_limit: settings_snapshot.monoize_honor_rate_limit,
        failure_classification_rules:
            monoize_core::monoize_routing::failures::CompiledFailureRules::new(
                settings_snapshot
                    .monoize_failure_classification_rules
                    .clone(),
            ),
        active_interval_seconds: settings_snapshot
            .monoize_active_probe_interval_seconds
            .max(1),
        active_success_threshold: settings_snapshot
            .monoize_active_probe_success_threshold
            .max(1),
        active_probe_model: settings_snapshot.monoize_active_probe_model.clone(),
        active_probe_stream: settings_snapshot.monoize_active_probe_stream,
        global_transforms: settings_snapshot.global_transforms.clone(),
        global_media_policy: settings_snapshot.global_media_policy.clone(),
        global_downstream_wire: settings_snapshot.global_downstream_wire.clone(),
        global_capability_overrides: settings_snapshot.global_capability_overrides.clone(),
        global_model_redirects: Vec::new(),
        compiled_global_model_redirects: Vec::new(),
        reasoning_suffix_map: settings_snapshot.reasoning_suffix_map.clone(),
        allow_free_when_unpriced: settings_snapshot.allow_free_when_unpriced,
        allow_free_when_missing_usage: settings_snapshot.allow_free_when_missing_usage,
        codex_model_ids: settings_snapshot.codex_model_ids.clone(),
        request_timeout_ms: settings_snapshot.monoize_request_timeout_ms.max(1),
        stream_idle_timeout_ms: settings_snapshot.monoize_stream_idle_timeout_ms.max(1),
        disconnect_mode: settings_snapshot.monoize_disconnect_mode,
        protocol_tool_rules: settings_snapshot.monoize_protocol_tool_rules.clone(),
        reasoning_budget_tiers: settings_snapshot.monoize_reasoning_budget_tiers,
        request_capture_enabled: settings_snapshot.monoize_request_capture_enabled,
        request_capture_max_total_bytes: settings_snapshot.monoize_request_capture_max_total_bytes,
        mask_sensitive_info: settings_snapshot.monoize_mask_sensitive_info,
        ssrf_policy: monoize_core::ssrf::SsrfPolicy::compile(
            settings_snapshot.monoize_ssrf_protection_enabled,
            &settings_snapshot.monoize_ssrf_allowlist,
        )
        .unwrap_or_default(),
        affinity_enabled: settings_snapshot.monoize_affinity_enabled,
        affinity_idle_ttl_seconds: settings_snapshot.monoize_affinity_idle_ttl_seconds.max(1),
        affinity_failback_mode: settings_snapshot.monoize_affinity_failback_mode,
        affinity_failback_delay_seconds: settings_snapshot.monoize_affinity_failback_delay_seconds,
    };
    let _ = runtime.set_global_model_redirects(settings_snapshot.global_model_redirects.clone());
    (runtime, host::PricingPolicy::from(settings_snapshot))
}

impl AppState {
    pub(crate) async fn apply_runtime_settings_update(
        &self,
        (next, prices): (MonoizeRuntimeConfig, host::PricingPolicy),
        routing_changed: bool,
    ) {
        // Session creation runs under the same runtime lock, so policy and prices cannot tear.
        let prices = Arc::new(prices);
        self.gateway
            .publish_runtime(next, routing_changed, || {
                *self.pricing.write().unwrap() = prices;
            })
            .await;
    }

    pub(crate) fn pricing_policy(&self) -> Arc<host::PricingPolicy> {
        self.pricing.read().unwrap().clone()
    }
}
