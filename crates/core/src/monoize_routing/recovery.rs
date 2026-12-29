//! Due breaker probes and their revision-guarded results. Hosts own scheduling and logging.
use super::{failures::RetryableFailureClass, *};
use crate::{gateway::Gateway, handlers::channel_probe::ChannelProbeOutcome};
use std::{collections::HashMap, sync::atomic::Ordering};
pub struct DueKey {
    pub key: String,
    pub trip_id: u64,
}

pub struct ProbeJob<'a> {
    pub due: &'a DueKey,
    pub provider: &'a MonoizeProvider,
    pub channel: &'a MonoizeChannel,
    pub probe: ChannelProbe<'a>,
    pub interval: u64,
    pub success_threshold: u32,
    pub timeout_ms: u64,
    pub stream: bool,
    pub rate_limit_wait: Option<u64>,
}

pub fn due_keys(state: &Gateway) -> (u64, HashMap<String, Vec<DueKey>>) {
    let health = state.channel_health.lock().unwrap();
    let now = jiff::Timestamp::now().as_second();
    let revision = state.routing_config_revision.load(Ordering::Acquire);
    let mut keys: HashMap<String, Vec<DueKey>> = HashMap::new();
    for (key, entry) in health.iter() {
        if !entry.is_unhealthy(now)
            || entry.recovery_mode != Some(RecoveryMode::Probe)
            || !entry
                .next_recovery_at
                .is_some_and(|deadline| now >= deadline)
        {
            continue;
        }
        if let Some(trip_id) = entry.trip_id {
            let channel_id = key.split_once("::").map_or(key.as_str(), |(id, _)| id);
            keys.entry(channel_id.to_owned()).or_default().push(DueKey {
                key: key.clone(),
                trip_id,
            });
        }
    }
    (revision, keys)
}

pub fn build_probe_jobs<'a>(
    due: &'a HashMap<String, Vec<DueKey>>,
    providers: &'a [MonoizeProvider],
    runtime: &MonoizeRuntimeConfig,
) -> Vec<ProbeJob<'a>> {
    let mut jobs = Vec::new();
    for provider in providers {
        for channel in &provider.channels {
            let Some(keys) = due.get(&channel.id) else {
                continue;
            };
            for due in keys {
                let model_key = due.key.split_once("::").map(|(_, model)| model);
                let logical_model = match (provider.per_model_circuit_break, model_key) {
                    (true, Some(model)) => Some(model),
                    (false, None) => select_channel_probe_model(
                        provider,
                        channel,
                        runtime.active_probe_model.as_deref(),
                    ),
                    _ => None,
                };
                let Some(probe) =
                    logical_model.and_then(|model| ChannelProbe::for_model(channel, model))
                else {
                    continue;
                };
                if probe.provider_type == MonoizeProviderType::Replicate {
                    continue;
                }
                jobs.push(ProbeJob {
                    due,
                    provider,
                    channel,
                    probe,
                    interval: runtime.probe_interval(provider, channel),
                    timeout_ms: runtime.request_timeout(provider),
                    stream: probe.is_completion() && runtime.probe_stream(provider, channel),
                    success_threshold: channel
                        .active_probe_success_threshold_override
                        .or(provider.active_probe_success_threshold_override)
                        .unwrap_or(runtime.active_success_threshold)
                        .max(1),
                    rate_limit_wait: runtime.rate_limit_wait(provider, channel),
                });
            }
        }
    }
    jobs
}

fn current_trip(entry: &ChannelHealthState, due: &DueKey, now: i64) -> bool {
    entry.trip_id == Some(due.trip_id) && entry.is_unhealthy(now)
}

pub fn can_dispatch(state: &Gateway, revision: u64, due: &DueKey) -> bool {
    let health = state.channel_health.lock().unwrap();
    state.routing_config_revision.load(Ordering::Acquire) == revision
        && health
            .get(&due.key)
            .is_some_and(|entry| current_trip(entry, due, jiff::Timestamp::now().as_second()))
}

pub fn update_health(
    state: &Gateway,
    revision: u64,
    job: &ProbeJob<'_>,
    outcome: &ChannelProbeOutcome,
) {
    let mut health = state.channel_health.lock().unwrap();
    // Revision advancement and the trip check share the health lock with the write.
    if state.routing_config_revision.load(Ordering::Acquire) != revision {
        return;
    }
    let Some(entry) = health.get_mut(&job.due.key) else {
        return;
    };
    let now = jiff::Timestamp::now().as_second();
    if !current_trip(entry, job.due, now) {
        return;
    }
    let wait = if outcome.ok {
        entry.probe_success_count = entry.probe_success_count.saturating_add(1);
        if entry.probe_success_count >= job.success_threshold {
            entry.mark_success(now);
            return;
        }
        job.interval
    } else {
        entry.probe_success_count = 0;
        recovery_wait(
            job.interval,
            job.rate_limit_wait,
            outcome.failure_class == Some(RetryableFailureClass::RateLimited),
            outcome.retry_after_seconds,
        )
    };
    entry.last_probe_at = Some(now);
    entry.next_recovery_at = Some(recovery_deadline(now, wait));
}

pub(crate) fn channel_recovery_mode(
    state: &Gateway,
    provider: &MonoizeProvider,
    channel: &MonoizeChannel,
    provider_type: MonoizeProviderType,
) -> RecoveryMode {
    use crate::gateway::ActiveProbes;
    let enabled = match state.active_probes {
        ActiveProbes::All => true,
        ActiveProbes::Off => false,
        ActiveProbes::Configured => {
            !channel.forward_client_key
                && !channel.models.is_empty()
                && (provider.active_probe_model_override.is_some()
                    || provider.active_probe_interval_seconds_override.is_some()
                    || provider.active_probe_stream_override.is_some()
                    || provider.active_probe_success_threshold_override.is_some()
                    || channel.active_probe_model_override.is_some()
                    || channel.active_probe_interval_seconds_override.is_some()
                    || channel.active_probe_stream_override.is_some()
                    || channel.active_probe_success_threshold_override.is_some())
        }
    };
    if !enabled || provider_type == MonoizeProviderType::Replicate {
        RecoveryMode::Timed
    } else {
        RecoveryMode::Probe
    }
}
