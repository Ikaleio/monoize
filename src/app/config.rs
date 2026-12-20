use super::*;

impl AppState {
    pub(crate) fn lock_health(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<String, ChannelHealthState>> {
        let started = std::time::Instant::now();
        let guard = self.channel_health.lock().unwrap();
        metrics::histogram!("monoize_health_lock_seconds").record(started.elapsed().as_secs_f64());
        guard
    }

    pub(crate) fn lock_affinity(&self) -> std::sync::MutexGuard<'_, ChannelAffinityCache> {
        let started = std::time::Instant::now();
        let guard = self.channel_affinity.lock().unwrap();
        metrics::histogram!("monoize_affinity_lock_seconds")
            .record(started.elapsed().as_secs_f64());
        guard
    }

    /// The primary settings writer and replica epoch poller each serialize
    /// publications. No request can observe the new settings with old fences.
    pub(crate) async fn apply_runtime_settings_update(
        &self,
        next: MonoizeRuntimeConfig,
        routing_changed: bool,
    ) {
        let old = self.monoize_runtime.read().await.clone();
        let reset_affinity = old.affinity_enabled != next.affinity_enabled
            || old.affinity_idle_ttl_seconds != next.affinity_idle_ttl_seconds
            || old.affinity_failback_mode != next.affinity_failback_mode
            || old.affinity_failback_delay_seconds != next.affinity_failback_delay_seconds;
        let reset_health = old.passive_failure_count_threshold
            != next.passive_failure_count_threshold
            || old.passive_cooldown_seconds != next.passive_cooldown_seconds
            || old.passive_window_seconds != next.passive_window_seconds
            || old.passive_rate_limit_cooldown_seconds != next.passive_rate_limit_cooldown_seconds
            || old.honor_rate_limit != next.honor_rate_limit
            || old.active_interval_seconds != next.active_interval_seconds
            || old.active_success_threshold != next.active_success_threshold
            || old.active_probe_model != next.active_probe_model
            || old.active_probe_stream != next.active_probe_stream
            || old.failure_classification_rules != next.failure_classification_rules;
        let refresh_ws = routing_changed || old.responses_ws_changed(&next);
        self.http_clients.set_ssrf_policy(next.ssrf_policy.clone());
        let next = Arc::new(next);
        {
            // Acquire the async guard first. Publish both revisions and the
            // new runtime under the affected cache locks without yielding.
            let mut runtime = self.monoize_runtime.write().await;
            let mut health = if reset_health {
                Some(self.channel_health.lock().unwrap())
            } else {
                None
            };
            let mut affinity = if reset_affinity {
                Some(self.channel_affinity.lock().unwrap())
            } else {
                None
            };
            if let Some(health) = health.as_mut() {
                self.routing_config_revision.fetch_add(1, Ordering::AcqRel);
                health.clear();
            }
            if let Some(affinity) = affinity.as_mut() {
                self.affinity_generation.fetch_add(1, Ordering::AcqRel);
                affinity.clear();
            }
            *runtime = next;
        }
        drop(old);
        if refresh_ws {
            self.refresh_responses_ws_pool().await;
        }
    }
}

#[derive(Debug, Clone)]
pub struct RuntimeConfig {
    pub listen: String,
    pub metrics_path: String,
    pub database_dsn: String,
    pub request_log_spool_dir: Option<std::path::PathBuf>,
    pub node: NodeSettings,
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
) -> MonoizeRuntimeConfig {
    let mut runtime = MonoizeRuntimeConfig {
        passive_failure_count_threshold: settings_snapshot.monoize_passive_failure_threshold.max(1),
        passive_cooldown_seconds: settings_snapshot.monoize_passive_cooldown_seconds.max(1),
        passive_window_seconds: settings_snapshot.monoize_passive_window_seconds.max(1),
        passive_rate_limit_cooldown_seconds: settings_snapshot
            .monoize_passive_rate_limit_cooldown_seconds
            .max(1),
        honor_rate_limit: settings_snapshot.monoize_honor_rate_limit,
        failure_classification_rules: crate::settings::CompiledFailureRules::new(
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
        pricing_model_aliases: settings_snapshot.pricing_model_aliases.clone(),
        allow_free_when_unpriced: settings_snapshot.allow_free_when_unpriced,
        allow_free_when_missing_usage: settings_snapshot.allow_free_when_missing_usage,
        tool_prices: settings_snapshot.tool_prices.clone(),
        codex_model_ids: settings_snapshot.codex_model_ids.clone(),
        request_timeout_ms: settings_snapshot.monoize_request_timeout_ms.max(1),
        stream_idle_timeout_ms: settings_snapshot.monoize_stream_idle_timeout_ms.max(1),
        enable_estimated_billing: settings_snapshot.monoize_enable_estimated_billing,
        extra_fields_whitelist: settings_snapshot.monoize_extra_fields_whitelist.clone(),
        billing_sensitive_fields: settings_snapshot.monoize_billing_sensitive_fields.clone(),
        protocol_tool_rules: settings_snapshot.monoize_protocol_tool_rules.clone(),
        reasoning_budget_tiers: settings_snapshot.monoize_reasoning_budget_tiers,
        strip_cross_protocol_nested_extra: settings_snapshot
            .monoize_strip_cross_protocol_nested_extra,
        request_capture_enabled: settings_snapshot.monoize_request_capture_enabled,
        request_capture_max_total_bytes: settings_snapshot.monoize_request_capture_max_total_bytes,
        mask_sensitive_info: settings_snapshot.monoize_mask_sensitive_info,
        ssrf_policy: crate::ssrf::SsrfPolicy::compile(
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
    runtime
}
