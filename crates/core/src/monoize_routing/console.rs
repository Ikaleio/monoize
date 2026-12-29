use super::recovery::channel_recovery_mode;
use super::{CreateMonoizeChannelInput, validate_channel_options};
use crate::error::{AppError, AppResult};
use crate::gateway::Gateway;
use crate::handlers::channel_probe::ChannelProbeOutcome;
use crate::handlers::routing::{health_key, now_ts};
use crate::monoize_routing::{ChannelHealthState, MonoizeChannel, MonoizeProvider};
use axum::http::StatusCode;
use serde::Deserialize;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::Ordering;

pub async fn record_channel_test_health(
    state: &Gateway,
    provider: &MonoizeProvider,
    channel: &MonoizeChannel,
    model_id: &str,
    revision: u64,
    outcome: &ChannelProbeOutcome,
) {
    // A manual test is an explicit operator check, so any failure trips an enabled breaker.
    if !(outcome.ok || provider.circuit_breaker_enabled) {
        return;
    }
    let key = health_key(
        &channel.id,
        provider.per_model_circuit_break.then_some(model_id),
    );
    let recovery = if outcome.ok {
        None
    } else {
        let mode = channel_recovery_mode(
            state,
            provider,
            channel,
            channel.effective_api_type(model_id).0,
        );
        let runtime = state.monoize_runtime.read().await;
        let wait = mode.ordinary_wait(
            runtime.probe_interval(provider, channel),
            runtime.passive_cooldown(channel),
        );
        Some((mode, wait))
    };
    let mut health = state.channel_health.lock().unwrap();
    if state.routing_config_revision.load(Ordering::Acquire) != revision
        || !crate::monoize_routing::prepare_channel_health_insert(&mut health, &key)
    {
        return;
    }
    let Some((mode, ordinary_wait)) = recovery else {
        health.entry(key).or_default().mark_success(now_ts());
        return;
    };
    let now = now_ts();
    let entry = health.entry(key).or_default();
    if !entry.is_unhealthy(now) {
        entry.trip(
            now,
            mode,
            ordinary_wait,
            None,
            false,
            outcome.retry_after_seconds,
        );
    }
}

fn health_timestamp(ts: Option<i64>) -> Option<String> {
    ts.and_then(|value| jiff::Timestamp::from_second(value).ok())
        .map(crate::timestamps::rfc3339)
}

#[derive(Default)]
pub struct ChannelHealthSummary {
    pub unhealthy: bool,
    pub next_recovery_at: Option<i64>,
    pub last_success_at: Option<i64>,
    pub last_probe_at: Option<i64>,
    pub probe_success_count: u32,
    pub unhealthy_models: Vec<String>,
}

#[derive(Clone, Copy)]
struct DisplayHealth {
    unhealthy: bool,
    next_recovery_at: Option<i64>,
    last_success_at: Option<i64>,
}

impl DisplayHealth {
    fn from_entry(entry: &ChannelHealthState, now: i64) -> Self {
        Self {
            unhealthy: entry.is_unhealthy(now),
            next_recovery_at: entry.next_recovery_at,
            last_success_at: entry.last_success_at,
        }
    }
}

impl ChannelHealthSummary {
    fn add(&mut self, entry: DisplayHealth, model: Option<&str>) {
        if entry.unhealthy {
            self.unhealthy = true;
            if let Some(next) = entry.next_recovery_at {
                self.next_recovery_at = Some(
                    self.next_recovery_at
                        .map_or(next, |current| current.min(next)),
                );
            }
            if let Some(model) = model {
                self.unhealthy_models.push(model.to_owned());
            }
        }
        self.last_success_at = self.last_success_at.max(entry.last_success_at);
    }
}

fn visit_health_keys(
    channel: &MonoizeChannel,
    per_model: bool,
    mut visit: impl FnMut(&str, Option<&str>),
) {
    if per_model {
        for model in channel.models.keys() {
            visit(&health_key(&channel.id, Some(model)), Some(model));
        }
    } else {
        visit(&channel.id, None);
    }
}

pub fn summarize_channel_health(
    channel: &MonoizeChannel,
    circuit_breaker_enabled: bool,
    per_model_circuit_break: bool,
    health: &HashMap<String, ChannelHealthState>,
    now: i64,
) -> ChannelHealthSummary {
    let mut summary = ChannelHealthSummary::default();
    if !circuit_breaker_enabled {
        return summary;
    }
    visit_health_keys(channel, per_model_circuit_break, |key, model| {
        if let Some(entry) = health.get(key) {
            summary.add(DisplayHealth::from_entry(entry, now), model);
            summary.last_probe_at = summary.last_probe_at.max(entry.last_probe_at);
            summary.probe_success_count =
                summary.probe_success_count.max(entry.probe_success_count);
        }
    });
    summary.unhealthy_models.sort_unstable();
    summary
}

#[derive(Default)]
pub struct HealthSnapshot(HashMap<String, DisplayHealth>);

impl HealthSnapshot {
    pub async fn capture(state: &Gateway, providers: &[MonoizeProvider]) -> Self {
        let mut pending = Vec::new();
        for provider in providers.iter().filter(|p| p.circuit_breaker_enabled) {
            for channel in &provider.channels {
                visit_health_keys(channel, provider.per_model_circuit_break, |key, _| {
                    pending.push((key.to_owned(), None));
                });
            }
        }
        // No model scans, formatting, allocation or indexing under the lock.
        {
            let health = state.channel_health.lock().unwrap();
            let now = now_ts();
            for (key, slot) in &mut pending {
                *slot = health
                    .get(key)
                    .map(|entry| DisplayHealth::from_entry(entry, now));
            }
        }
        Self(
            pending
                .into_iter()
                .filter_map(|(key, entry)| Some((key, entry?)))
                .collect(),
        )
    }
}

pub fn apply_provider_runtime(provider: &mut MonoizeProvider, health: &HealthSnapshot) {
    for channel in &mut provider.channels {
        let mut summary = ChannelHealthSummary::default();
        if provider.circuit_breaker_enabled {
            visit_health_keys(channel, provider.per_model_circuit_break, |key, model| {
                if let Some(entry) = health.0.get(key) {
                    summary.add(*entry, model);
                }
            });
            summary.unhealthy_models.sort_unstable();
        }
        channel._healthy = Some(!summary.unhealthy);
        channel._health_status = Some(
            if summary.unhealthy {
                "unhealthy"
            } else {
                "healthy"
            }
            .to_owned(),
        );
        channel._last_success_at = health_timestamp(summary.last_success_at);
        channel._unhealthy_models = Some(summary.unhealthy_models);
        channel._next_recovery_at = health_timestamp(summary.next_recovery_at);
    }
}

pub async fn provider_with_runtime(
    state: &Gateway,
    mut provider: MonoizeProvider,
) -> MonoizeProvider {
    let health = HealthSnapshot::capture(state, std::slice::from_ref(&provider)).await;
    apply_provider_runtime(&mut provider, &health);
    provider
}

#[derive(Debug, Serialize)]
struct ModelRuntimeChannel {
    channel_id: String,
    channel_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_recovery_at: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ProviderModelRuntimeStatus {
    model: String,
    availability_status: &'static str,
    eligible_channel_count: usize,
    available_channel_count: usize,
    breaker_channels: Vec<ModelRuntimeChannel>,
    pricing_status: &'static str,
    unpriced_channels: Vec<ModelRuntimeChannel>,
}

fn sort_runtime_channels(channels: &mut [ModelRuntimeChannel]) {
    channels.sort_by(|left, right| {
        left.channel_name
            .cmp(&right.channel_name)
            .then_with(|| left.channel_id.cmp(&right.channel_id))
    });
}

pub fn build_provider_model_runtime_statuses(
    provider: &MonoizeProvider,
    unpriced_entries: &HashSet<(&str, &str)>,
    health: &HealthSnapshot,
) -> Vec<ProviderModelRuntimeStatus> {
    let mut models: BTreeMap<&str, Vec<&MonoizeChannel>> = BTreeMap::new();
    for channel in &provider.channels {
        for model in channel.models.keys() {
            models.entry(model).or_default().push(channel);
        }
    }
    models
        .into_iter()
        .map(|(model, mapped_channels)| {
            let eligible_channels: Vec<&MonoizeChannel> = mapped_channels
                .iter()
                .copied()
                .filter(|channel| channel.enabled && channel.weight > 0)
                .collect();
            let mut breaker_channels: Vec<ModelRuntimeChannel> = eligible_channels
                .iter()
                .copied()
                .filter_map(|channel| {
                    if !provider.circuit_breaker_enabled {
                        return None;
                    }
                    let entry = if provider.per_model_circuit_break {
                        health.0.get(&health_key(&channel.id, Some(model)))
                    } else {
                        health.0.get(&channel.id)
                    }?;
                    entry.unhealthy.then(|| ModelRuntimeChannel {
                        channel_id: channel.id.clone(),
                        channel_name: channel.name.clone(),
                        next_recovery_at: health_timestamp(entry.next_recovery_at),
                    })
                })
                .collect();
            sort_runtime_channels(&mut breaker_channels);

            let eligible_channel_count = eligible_channels.len();
            let available_channel_count = eligible_channel_count - breaker_channels.len();
            let availability_status = if eligible_channel_count > 0 && available_channel_count == 0
            {
                "unavailable"
            } else if available_channel_count < eligible_channel_count {
                "degraded"
            } else {
                "healthy"
            };

            let mut unpriced_channels: Vec<ModelRuntimeChannel> = mapped_channels
                .iter()
                .copied()
                .filter(|channel| unpriced_entries.contains(&(channel.id.as_str(), model)))
                .map(|channel| ModelRuntimeChannel {
                    channel_id: channel.id.clone(),
                    channel_name: channel.name.clone(),
                    next_recovery_at: None,
                })
                .collect();
            sort_runtime_channels(&mut unpriced_channels);
            let pricing_status = if unpriced_channels.is_empty() {
                "complete"
            } else if unpriced_channels.len() == mapped_channels.len() {
                "missing"
            } else {
                "partial"
            };

            ProviderModelRuntimeStatus {
                model: model.to_owned(),
                availability_status,
                eligible_channel_count,
                available_channel_count,
                breaker_channels,
                pricing_status,
                unpriced_channels,
            }
        })
        .collect()
}

/// One `list_providers` entry: the provider plus its live usage and pricing state.
#[derive(Serialize)]
pub struct ProviderListEntry {
    #[serde(flatten)]
    pub provider: MonoizeProvider,
    pub live_usage: Value,
    pub unpriced_model_count: usize,
    pub unpriced_model_ids: Vec<String>,
    pub model_runtime_statuses: Vec<ProviderModelRuntimeStatus>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetChannelEnabledRequest {
    pub enabled: bool,
    pub expected_updated_at: Option<jiff::Timestamp>,
}

pub fn validate_channel_proxy_urls(channels: &[CreateMonoizeChannelInput]) -> AppResult<()> {
    for (index, channel) in channels.iter().enumerate() {
        if let Some(url) = channel
            .proxy_url
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            && let Err(detail) = crate::http_clients::parse_channel_proxy_url(url)
        {
            return Err(
                AppError::new(StatusCode::BAD_REQUEST, "invalid_request", detail)
                    .with_param(format!("channels[{index}].proxy_url")),
            );
        }
    }
    Ok(())
}

/// CP-INV-16a: reports the first offending Channel through `param`.
pub fn validate_channel_protocols(channels: &[CreateMonoizeChannelInput]) -> AppResult<()> {
    for (index, channel) in channels.iter().enumerate() {
        crate::monoize_routing::channel_chat_dialect(channel).map_err(|message| {
            AppError::new(StatusCode::BAD_REQUEST, "invalid_request", message)
                .with_param(format!("channels[{index}].chat_dialect"))
        })?;
        validate_channel_options(index, channel).map_err(|(param, message)| {
            AppError::new(StatusCode::BAD_REQUEST, "invalid_request", message).with_param(param)
        })?;
    }
    Ok(())
}

/// Built-ins only. A host with a script engine may add its own rules.
pub fn builtins() -> Vec<Value> {
    crate::transforms::rules::ALL
        .iter()
        .map(|rule| {
            json!({
                "type_id": rule.id,
                "name": localized_text_object(rule.name),
                "description": localized_text_object(rule.description),
                "supported_phases": rule.phases,
                "supported_scopes": rule.scopes,
                "config_schema": (rule.schema)(),
            })
        })
        .collect()
}
fn localized_text_object(entries: crate::transforms::LocalizedText) -> Value {
    let mut map = serde_json::Map::new();
    for (language, text) in entries {
        map.insert((*language).to_string(), Value::String((*text).to_string()));
    }
    Value::Object(map)
}

/// Live-usage aggregate window (`user-live-usage.spec.md` LU-4).
pub const LIVE_USAGE_WINDOW_SECONDS: i64 = 60;

#[derive(Debug, Default, Clone, Copy)]
pub struct ProviderLiveUsage {
    pub rpm: i64,
    pub tpm: i64,
}
impl ProviderLiveUsage {
    /// The console measures both rates over the same window.
    pub fn window(self) -> Value {
        json!({"window_seconds":LIVE_USAGE_WINDOW_SECONDS,"rpm":self.rpm,"tpm":self.tpm})
    }
}
