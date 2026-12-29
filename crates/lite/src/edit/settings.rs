use super::{DocumentMut, Error, Item, Table, View, field};
use monoize_core::{
    media::MediaPolicy,
    monoize_routing::redirects::ModelRedirectRule,
    monoize_routing::{AffinityFailbackMode, MonoizeRuntimeConfig},
    transforms::TransformRuleConfig,
    urp::{capabilities::ScopedCapabilityOverride, compat::wire::DownstreamWireOptions},
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SettingsPatch {
    global_model_redirects: Option<Vec<ModelRedirectRule>>,
    codex_model_ids: Option<Vec<String>>,
    global_transforms: Option<Vec<TransformRuleConfig>>,
    global_media_policy: Option<MediaPolicy>,
    global_downstream_wire: Option<DownstreamWireOptions>,
    global_capability_overrides: Option<Vec<ScopedCapabilityOverride>>,
    monoize_request_timeout_ms: Option<u64>,
    monoize_stream_idle_timeout_ms: Option<u64>,
    monoize_mask_sensitive_info: Option<bool>,
    monoize_ssrf_protection_enabled: Option<bool>,
    monoize_ssrf_allowlist: Option<Vec<String>>,
}

#[derive(Clone, Serialize)]
pub(crate) struct Settings {
    #[serde(flatten)]
    editable: SettingsPatch,
    reasoning_suffix_map: HashMap<String, String>,
    monoize_active_probe_interval_seconds: u64,
    monoize_active_probe_success_threshold: u32,
    monoize_active_probe_model: Option<String>,
    monoize_active_probe_stream: bool,
    monoize_affinity_enabled: bool,
    monoize_affinity_idle_ttl_seconds: u64,
    monoize_affinity_failback_mode: AffinityFailbackMode,
    monoize_affinity_failback_delay_seconds: u64,
    monoize_passive_failure_threshold: u32,
    monoize_passive_cooldown_seconds: u64,
    monoize_passive_window_seconds: u64,
    monoize_passive_rate_limit_cooldown_seconds: u64,
    monoize_honor_rate_limit: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self::new(
            &MonoizeRuntimeConfig {
                request_timeout_ms: super::super::config::DEFAULT_REQUEST_MS,
                stream_idle_timeout_ms: super::super::config::DEFAULT_IDLE_MS,
                ..Default::default()
            },
            Vec::new(),
        )
    }
}

impl Settings {
    pub(crate) fn timeout(&self) -> u64 {
        self.editable
            .monoize_request_timeout_ms
            .unwrap_or(crate::config::DEFAULT_REQUEST_MS)
    }
    // The editor changes the root policy. Showing a profile overlay here would
    // save its redirects and transforms a second time into the global list.
    pub(super) fn global(&mut self, root: &crate::config::LiteConfig) {
        let policy = &root.policy;
        let fields = &mut self.editable;
        fields.global_model_redirects = Some(policy.redirects.clone());
        fields.global_transforms = Some(policy.transforms.clone());
        fields.global_media_policy = Some(policy.media_policy.clone().unwrap_or_default());
        fields.global_downstream_wire = Some(policy.downstream_wire.clone().unwrap_or_default());
        fields.global_capability_overrides = Some(policy.capability_overrides.clone());
        fields.codex_model_ids = Some(policy.codex_models.clone().unwrap_or_else(|| {
            crate::config::exact_models(
                &root.upstreams,
                policy.advertise_models.as_deref().unwrap_or_default(),
            )
        }));
    }
    pub(super) fn new(runtime: &MonoizeRuntimeConfig, allowlist: Vec<String>) -> Self {
        Self {
            editable: SettingsPatch {
                global_model_redirects: Some(runtime.global_model_redirects.clone()),
                codex_model_ids: Some(runtime.codex_model_ids.clone()),
                global_transforms: Some(runtime.global_transforms.clone()),
                global_media_policy: Some(runtime.global_media_policy.clone()),
                global_downstream_wire: Some(runtime.global_downstream_wire.clone()),
                global_capability_overrides: Some(runtime.global_capability_overrides.clone()),
                monoize_request_timeout_ms: Some(runtime.request_timeout_ms),
                monoize_stream_idle_timeout_ms: Some(runtime.stream_idle_timeout_ms),
                monoize_mask_sensitive_info: Some(runtime.mask_sensitive_info),
                monoize_ssrf_protection_enabled: Some(runtime.ssrf_policy.is_enabled()),
                monoize_ssrf_allowlist: Some(allowlist),
            },
            reasoning_suffix_map: runtime.reasoning_suffix_map.clone(),
            monoize_active_probe_interval_seconds: runtime.active_interval_seconds,
            monoize_active_probe_success_threshold: runtime.active_success_threshold,
            monoize_active_probe_model: runtime.active_probe_model.clone(),
            monoize_active_probe_stream: runtime.active_probe_stream,
            monoize_affinity_enabled: runtime.affinity_enabled,
            monoize_affinity_idle_ttl_seconds: runtime.affinity_idle_ttl_seconds,
            monoize_affinity_failback_mode: runtime.affinity_failback_mode,
            monoize_affinity_failback_delay_seconds: runtime.affinity_failback_delay_seconds,
            monoize_passive_failure_threshold: runtime.passive_failure_count_threshold,
            monoize_passive_cooldown_seconds: runtime.passive_cooldown_seconds,
            monoize_passive_window_seconds: runtime.passive_window_seconds,
            monoize_passive_rate_limit_cooldown_seconds: runtime
                .passive_rate_limit_cooldown_seconds,
            monoize_honor_rate_limit: runtime.honor_rate_limit,
        }
    }
}

impl SettingsPatch {
    pub(crate) fn apply(mut self, doc: &mut DocumentMut, current: &View) -> Result<(), Error> {
        let old = &current.settings.editable;
        for timeout in [
            &mut self.monoize_request_timeout_ms,
            &mut self.monoize_stream_idle_timeout_ms,
        ]
        .into_iter()
        .flatten()
        {
            *timeout = (*timeout).max(1);
        }
        let defaults = Settings::default().editable;
        if let Some(ids) = self.codex_model_ids {
            field(
                doc.as_table_mut(),
                "codex_models",
                &ids,
                old.codex_model_ids.as_ref(),
            )?;
        }
        macro_rules! update {
            ($($name:ident => $key:literal),+ $(,)?) => {$(
                if let Some(value) = self.$name && old.$name.as_ref() != Some(&value) {
                    if defaults.$name.as_ref() == Some(&value) {
                        doc.remove($key);
                    } else {
                        field(doc.as_table_mut(), $key, &value, old.$name.as_ref())?;
                    }
                }
            )+};
        }
        update!(
            global_model_redirects => "redirects",
            global_transforms => "transforms",
            global_media_policy => "media_policy",
            global_downstream_wire => "downstream_wire",
            global_capability_overrides => "capability_overrides",
            monoize_request_timeout_ms => "request_timeout_ms",
            monoize_stream_idle_timeout_ms => "stream_idle_timeout_ms",
            monoize_mask_sensitive_info => "mask_sensitive_info",
        );
        if self
            .monoize_ssrf_protection_enabled
            .is_some_and(|v| Some(v) != old.monoize_ssrf_protection_enabled)
            || self
                .monoize_ssrf_allowlist
                .as_ref()
                .is_some_and(|v| Some(v) != old.monoize_ssrf_allowlist.as_ref())
        {
            let ssrf = doc
                .entry("ssrf")
                .or_insert_with(|| Item::Table(Table::new()))
                .as_table_like_mut()
                .ok_or_else(|| super::invalid("ssrf must be a table."))?;
            if let Some(v) = self.monoize_ssrf_protection_enabled {
                if v {
                    ssrf.remove("enabled");
                } else {
                    field(
                        ssrf,
                        "enabled",
                        &v,
                        old.monoize_ssrf_protection_enabled.as_ref(),
                    )?;
                }
            }
            if let Some(v) = self.monoize_ssrf_allowlist {
                if v.is_empty() {
                    ssrf.remove("allowlist");
                } else {
                    field(ssrf, "allowlist", &v, old.monoize_ssrf_allowlist.as_ref())?;
                }
            }
            if ssrf.is_empty() {
                doc.remove("ssrf");
            }
        }
        Ok(())
    }
}
