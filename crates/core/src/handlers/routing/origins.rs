use super::*;
use crate::monoize_routing::recovery::channel_recovery_mode;

impl BreakerPolicy {
    pub(super) fn resolve(
        state: &Gateway,
        provider: &MonoizeProvider,
        channel: &MonoizeChannel,
        api: ProviderType,
    ) -> Self {
        let runtime = &state.request_config().runtime;
        Self {
            passive_failure_count_threshold: channel
                .passive_failure_count_threshold_override
                .unwrap_or(runtime.passive_failure_count_threshold)
                .max(1),
            passive_cooldown_seconds: runtime.passive_cooldown(channel),
            passive_window_seconds: channel
                .passive_window_seconds_override
                .unwrap_or(runtime.passive_window_seconds)
                .max(1),
            rate_limit_wait: runtime.rate_limit_wait(provider, channel),
            probe_interval: runtime.probe_interval(provider, channel),
            recovery_mode: channel_recovery_mode(state, provider, channel, api),
        }
    }
}

type ProviderOriginsMap<'a> = (HashMap<&'a str, String>, HashMap<String, Arc<[OriginPeer]>>);

pub(super) fn collect_provider_origins<'a>(
    state: &Gateway,
    provider: &'a MonoizeProvider,
    model: &str,
) -> ProviderOriginsMap<'a> {
    let mut channel_origins = HashMap::new();
    let mut origin_peers: HashMap<String, Vec<OriginPeer>> = HashMap::new();
    for channel in provider
        .channels
        .iter()
        .filter(|channel| channel.enabled && channel.weight > 0)
    {
        if let Some(origin) = channel_origin_key(&channel.base_url) {
            if provider.circuit_breaker_enabled {
                origin_peers
                    .entry(origin.clone())
                    .or_default()
                    .push(OriginPeer {
                        channel_id: channel.id.clone(),
                        breaker: BreakerPolicy::resolve(
                            state,
                            provider,
                            channel,
                            channel.effective_api_type(model).0,
                        ),
                    });
            }
            channel_origins.insert(channel.id.as_str(), origin);
        }
    }
    let origin_peers = origin_peers
        .into_iter()
        .filter(|(_, peers)| peers.len() > 1)
        .map(|(origin, peers)| (origin, Arc::from(peers)))
        .collect();
    (channel_origins, origin_peers)
}
