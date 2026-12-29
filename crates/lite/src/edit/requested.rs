use super::{Error, invalid};
use jiff::Timestamp;
use monoize_core::monoize_routing::{
    CreateMonoizeChannelInput, CreateMonoizeProviderInput, MonoizeChannel, MonoizeProvider,
    MonoizeProviderType, UpdateMonoizeProviderInput, channel_chat_dialect,
};

// Build the intended configuration independently of TOML inheritance. The
// post-write check compares this with what the gateway will actually parse.
fn requested_channels(
    id: &str,
    old: &[MonoizeChannel],
    inputs: Vec<CreateMonoizeChannelInput>,
) -> Result<Vec<MonoizeChannel>, Error> {
    let mut channels = Vec::with_capacity(inputs.len());
    for (i, input) in inputs.into_iter().enumerate() {
        let prev = old.iter().find(|p| Some(&p.id) == input.id.as_ref());
        let dialect = channel_chat_dialect(&input).map_err(invalid)?;
        let key = input.api_key.filter(|s| !s.trim().is_empty());
        let forward_client_key = key.is_none() && prev.is_some_and(|c| c.forward_client_key);
        let api_key = key
            .or_else(|| prev.map(|c| c.api_key.clone()))
            .ok_or_else(|| invalid("A new channel needs an API key."))?;
        let responses = if input.provider_type == MonoizeProviderType::Responses {
            match input.responses {
                Some(value) => value.filter(|r| *r != Default::default()),
                None => prev.and_then(|p| p.responses),
            }
        } else {
            None
        };
        let id = input.id.unwrap_or_else(|| {
            if i == 0 && old.is_empty() {
                format!("{id}:1")
            } else {
                uuid::Uuid::new_v4().simple().to_string()
            }
        });
        channels.push(MonoizeChannel {
            id,
            name: input.name,
            provider_type: input.provider_type,
            base_url: input.base_url,
            api_key,
            forward_client_key,
            weight: input.weight,
            enabled: input.enabled,
            models: input.models,
            wildcard_models: Vec::new(),
            proxy_url: input.proxy_url.filter(|s| !s.trim().is_empty()),
            extra_headers: input.extra_headers.filter(|headers| !headers.is_empty()),
            responses,
            chat_dialect: dialect,
            model_overrides: input
                .model_overrides
                .unwrap_or_else(|| prev.map(|c| c.model_overrides.clone()).unwrap_or_default()),
            passive_failure_count_threshold_override: input
                .passive_failure_count_threshold_override,
            passive_cooldown_seconds_override: input.passive_cooldown_seconds_override,
            passive_window_seconds_override: input.passive_window_seconds_override,
            passive_rate_limit_cooldown_seconds_override: input
                .passive_rate_limit_cooldown_seconds_override,
            affinity_enabled_override: input.affinity_enabled_override,
            affinity_idle_ttl_seconds_override: input.affinity_idle_ttl_seconds_override,
            affinity_failback_mode_override: input.affinity_failback_mode_override,
            affinity_failback_delay_seconds_override: input
                .affinity_failback_delay_seconds_override,
            session_affinity_auto: input.session_affinity_auto,
            websocket_supported: input.websocket_supported,
            ip_version: input.ip_version,
            honor_rate_limit_override: input.honor_rate_limit_override,
            active_probe_interval_seconds_override: input.active_probe_interval_seconds_override,
            active_probe_success_threshold_override: input.active_probe_success_threshold_override,
            active_probe_model_override: input.active_probe_model_override,
            active_probe_stream_override: input.active_probe_stream_override,
            _healthy: None,
            _last_success_at: None,
            _health_status: None,
            _unhealthy_models: None,
            _next_recovery_at: None,
        });
    }
    Ok(channels)
}

pub(super) fn create(id: &str, body: CreateMonoizeProviderInput) -> Result<MonoizeProvider, Error> {
    let channels = requested_channels(id, &[], body.channels)?;
    Ok(MonoizeProvider {
        id: id.into(),
        name: body.name,
        channels,
        priority: 0,
        enabled: body.enabled,
        max_retries: body.max_retries,
        channel_max_retries: body.channel_max_retries,
        channel_retry_interval_ms: body.channel_retry_interval_ms,
        circuit_breaker_enabled: body.circuit_breaker_enabled,
        per_model_circuit_break: body.per_model_circuit_break,
        transforms: body.transforms,
        media_policy: body.media_policy,
        downstream_wire: body.downstream_wire,
        capability_overrides: body.capability_overrides,
        forwarding: body.forwarding,
        honor_rate_limit_override: body.honor_rate_limit_override,
        active_probe_interval_seconds_override: body.active_probe_interval_seconds_override,
        active_probe_success_threshold_override: body.active_probe_success_threshold_override,
        active_probe_model_override: body.active_probe_model_override,
        active_probe_stream_override: body.active_probe_stream_override,
        request_timeout_ms_override: body.request_timeout_ms_override,
        group_ids: vec!["lite".into()],
        allow_free_when_unpriced_override: None,
        allow_free_when_missing_usage_override: None,
        created_at: Timestamp::UNIX_EPOCH,
        updated_at: Timestamp::UNIX_EPOCH,
    })
}

pub(super) fn update(
    old: &MonoizeProvider,
    body: UpdateMonoizeProviderInput,
) -> Result<MonoizeProvider, Error> {
    let mut next = old.clone();
    macro_rules! assign {
        ($($name:ident),+ $(,)?)=>{$(
            if let Some(value)=body.$name{next.$name=value;}
        )+};
    }
    assign!(
        name,
        enabled,
        max_retries,
        channel_max_retries,
        channel_retry_interval_ms,
        circuit_breaker_enabled,
        per_model_circuit_break,
        transforms,
        media_policy,
        downstream_wire,
        capability_overrides,
        forwarding,
        honor_rate_limit_override,
        active_probe_interval_seconds_override,
        active_probe_success_threshold_override,
        active_probe_model_override,
        active_probe_stream_override,
        request_timeout_ms_override
    );
    if let Some(inputs) = body.channels {
        next.channels = requested_channels(&old.id, &old.channels, inputs)?;
    }
    Ok(next)
}
