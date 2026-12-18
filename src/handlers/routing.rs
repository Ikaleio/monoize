use super::*;
use crate::monoize_routing::{ChannelHealthState, MonoizeChannel, RecoveryMode, RoutingCatalog};
use crate::settings::BUILTIN_REASONING_EFFORT_SUFFIXES;
use std::sync::atomic::Ordering;

mod headers;

use headers::extra_session_cache_header_value;
pub(super) use headers::{
    anthropic_client_headers, attempt_extra_headers, build_upstream_headers,
    derive_session_affinity_from_urp, resolve_session_affinity_value, sanitize_session_affinity,
};

pub(crate) fn now_ts() -> i64 {
    chrono::Utc::now().timestamp()
}

/// PX6/PX7: effective outbound client for one attempt's Channel (custom proxy wins,
/// then node-global, else direct). Construction failure fails closed.
pub(super) fn client_http_for_attempt(
    state: &AppState,
    attempt: &MonoizeAttempt,
) -> Result<reqwest::Client, AppError> {
    state
        .http_clients
        .for_channel_proxy(attempt.proxy_url.as_deref())
        .map_err(|detail| {
            AppError::new(
                StatusCode::BAD_GATEWAY,
                "upstream_proxy_config_invalid",
                detail,
            )
        })
}

pub(crate) fn health_key(channel_id: &str, model: Option<&str>) -> String {
    match model {
        Some(m) => format!("{channel_id}::{m}"),
        None => channel_id.to_string(),
    }
}

pub(super) fn channel_origin_key(base_url: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(base_url.trim()).ok()?;
    let scheme = parsed.scheme().to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let host = parsed.host_str()?.to_ascii_lowercase();
    let port = parsed.port_or_known_default()?;
    Some(format!("{scheme}://{host}:{port}"))
}

pub(super) fn is_shared_origin_status(status: Option<u16>) -> bool {
    matches!(status, Some(502 | 503 | 524))
}

pub(crate) fn channel_recovery_mode(state: &AppState, provider_type: ProviderType) -> RecoveryMode {
    if state.node.is_replica() || provider_type == ProviderType::Replicate {
        RecoveryMode::Timed
    } else {
        RecoveryMode::Probe
    }
}

pub(super) fn upstream_path(provider_type: ProviderType) -> &'static str {
    match provider_type {
        ProviderType::Responses => "/v1/responses",
        ProviderType::ChatCompletion => "/v1/chat/completions",
        ProviderType::Messages => "/v1/messages",
        ProviderType::Gemini => "/v1beta/models",
        ProviderType::OpenaiImage => "/v1/images/generations",
        ProviderType::OpenrouterImage => "/v1/images",
        ProviderType::Replicate => "/v1/predictions",
        ProviderType::SystemOne => crate::decision::DecisionFormat::SystemOne.upstream_path(),
        ProviderType::OpenaiDecisions => {
            crate::decision::DecisionFormat::OpenaiDecisions.upstream_path()
        }
    }
}

pub(super) fn upstream_path_for_model(
    provider_type: ProviderType,
    model: &str,
    stream: bool,
) -> String {
    match provider_type {
        ProviderType::Gemini => {
            let model = gemini_upstream_model(model);
            if stream {
                gemini_model_path(model, "streamGenerateContent?alt=sse")
            } else {
                gemini_model_path(model, "generateContent")
            }
        }
        ProviderType::Replicate => {
            let model = model.trim();
            if let Some(stripped) = model.strip_prefix("deployment:") {
                format!("/v1/deployments/{stripped}/predictions")
            } else if model.contains(':') {
                "/v1/predictions".to_string()
            } else {
                format!("/v1/models/{model}/predictions")
            }
        }
        _ => upstream_path(provider_type).to_string(),
    }
}

pub(super) fn gemini_upstream_model(model: &str) -> &str {
    let model = model.trim();
    model.strip_prefix("models/").unwrap_or(model)
}

pub(super) fn gemini_model_path(model: &str, action: &str) -> String {
    const PATH_ESCAPES: &percent_encoding::AsciiSet = &percent_encoding::CONTROLS
        .add(b' ')
        .add(b'"')
        .add(b'#')
        .add(b'%')
        .add(b'<')
        .add(b'>')
        .add(b'?')
        .add(b'\\')
        .add(b'`')
        .add(b'{')
        .add(b'}');
    let model = percent_encoding::utf8_percent_encode(model, PATH_ESCAPES);
    format!("/v1beta/models/{model}:{action}")
}

pub(super) async fn resolve_model_suffix(
    state: &AppState,
    req: &mut urp::UrpRequest,
) -> AppResult<String> {
    let requested_model = req.model.as_str();
    let settings_map = &state.request_config().runtime.reasoning_suffix_map;
    let has_matching_suffix = settings_map
        .keys()
        .map(String::as_str)
        .chain(BUILTIN_REASONING_EFFORT_SUFFIXES.iter().map(|(s, _)| *s))
        .any(|suffix| {
            requested_model
                .strip_suffix(suffix)
                .is_some_and(|base| !base.is_empty())
        });
    if !has_matching_suffix {
        return Ok(req.model.clone());
    }
    let routes = state.request_routes().await.map_err(|error| {
        AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", error)
    })?;
    if routes.contains_model(requested_model) {
        return Ok(req.model.clone());
    }
    let available = |(suffix, _): &(&str, &str)| {
        requested_model
            .strip_suffix(*suffix)
            .is_some_and(|base| !base.is_empty() && routes.contains_model(base))
    };
    // A configured suffix takes precedence over built-ins. Among configured
    // matches, the longest suffix wins (e.g. -nothinking before -thinking).
    let selection = settings_map
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .filter(available)
        .max_by_key(|(suffix, _)| suffix.len())
        .or_else(|| {
            BUILTIN_REASONING_EFFORT_SUFFIXES
                .iter()
                .copied()
                .find(available)
        });
    if let Some((suffix, effort)) = selection {
        req.model.truncate(requested_model.len() - suffix.len());
        req.reasoning
            .get_or_insert_with(urp::ReasoningConfig::default)
            .effort
            .get_or_insert_with(|| urp::ReasoningEffort::from_wire(effort));
    }
    Ok(req.model.clone())
}

/// AT-4: the set of effective API types that an endpoint may route to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RouteSurface {
    /// Generation and embeddings.
    Generation,
    Compact,
    /// Token counting, which only `messages` and `gemini` attempts serve (DMC2).
    CountTokens,
    /// `/v1/systemone` and `/v1/decisions`.
    Decision,
}

impl RouteSurface {
    fn admits(self, provider_type: ProviderType) -> bool {
        match self {
            Self::Generation => provider_type.decision_format().is_none(),
            Self::Compact => provider_type == ProviderType::Responses,
            Self::CountTokens => {
                matches!(provider_type, ProviderType::Messages | ProviderType::Gemini)
            }
            Self::Decision => provider_type.decision_format().is_some(),
        }
    }
}

pub(super) async fn build_monoize_attempts(
    state: &AppState,
    urp: &RequestRoutingMeta,
    auth: &crate::auth::AuthResult,
) -> AppResult<Vec<MonoizeAttempt>> {
    build_attempts(state, urp, auth, RouteSurface::Generation).await
}

pub(super) async fn build_decision_attempts(
    state: &AppState,
    urp: &RequestRoutingMeta,
    auth: &crate::auth::AuthResult,
) -> AppResult<Vec<MonoizeAttempt>> {
    build_attempts(state, urp, auth, RouteSurface::Decision).await
}

pub(super) async fn build_count_attempts(
    state: &AppState,
    urp: &RequestRoutingMeta,
    auth: &crate::auth::AuthResult,
) -> AppResult<Vec<MonoizeAttempt>> {
    build_attempts(state, urp, auth, RouteSurface::CountTokens).await
}

pub(super) async fn build_compact_attempts(
    state: &AppState,
    urp: &RequestRoutingMeta,
    auth: &crate::auth::AuthResult,
) -> AppResult<Vec<MonoizeAttempt>> {
    build_attempts(state, urp, auth, RouteSurface::Compact).await
}

async fn apply_pricing_and_group_ratios(
    state: &AppState,
    model: &str,
    attempts: Vec<MonoizeAttempt>,
) -> AppResult<Vec<MonoizeAttempt>> {
    // MP-R8: one set-based query for all distinct pricing keys.
    let config = state.request_config();
    let pricing_snapshot = config
        .prices
        .get_or_try_init(|| build_model_price_snapshot(state, &attempts, model))
        .await?;

    // MP-G2: billing ratios come from the cached group registry (DPT-RC8).
    let group_billing_ratios = if attempts
        .iter()
        .any(|attempt| attempt.billing_group_id.is_some())
    {
        Some(
            config
                .group_ratios
                .get_or_try_init(|| state.user_store.group_billing_ratios())
                .await
                .map_err(|e| {
                    AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e)
                })?,
        )
    } else {
        None
    };

    let mut blocked_models: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut allowed_attempts = Vec::with_capacity(attempts.len());
    for mut attempt in attempts {
        let (pricing_model_key, model_price) =
            pricing_snapshot.resolve(&attempt.upstream_model, model);
        // MP-F2: an unpriced attempt is billable only under the effective
        // `allow_free_when_unpriced` flag.
        if model_price.is_none() && !attempt.allow_free_when_unpriced {
            blocked_models.insert(pricing_model_key);
            continue;
        }
        if let Some(group_id) = attempt.billing_group_id.as_deref()
            && let Some(ratio) = group_billing_ratios.and_then(|ratios| ratios.get(group_id))
        {
            attempt.group_billing_ratio = Multiplier::parse(ratio).map_err(|err| {
                AppError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal_error",
                    format!("group {group_id} has invalid billing_ratio: {err}"),
                )
            })?;
        }
        attempt.pricing_model_key = pricing_model_key;
        attempt.model_price = model_price;
        allowed_attempts.push(attempt);
    }

    if allowed_attempts.is_empty() && !blocked_models.is_empty() {
        let blocked_list = blocked_models.into_iter().collect::<Vec<_>>().join(", ");
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "model_pricing_required",
            format!("pricing metadata required for model(s): {blocked_list}"),
        ));
    }
    Ok(allowed_attempts)
}

pub(super) async fn request_catalog(state: &AppState) -> AppResult<&RoutingCatalog> {
    state
        .request_routes()
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "provider_store_error", e))
}

async fn build_attempts(
    state: &AppState,
    urp: &RequestRoutingMeta,
    auth: &crate::auth::AuthResult,
    surface: RouteSurface,
) -> AppResult<Vec<MonoizeAttempt>> {
    let providers = request_catalog(state)
        .await?
        .providers_for_model(&urp.model);
    // R-GRP-2: rank providers by the position of the first effective group they
    // serve; the stable sort keeps priority order within the same rank.
    let mut ranked_providers = (0..providers.len()).collect::<Vec<_>>();
    ranked_providers.sort_by_key(|&index| {
        crate::users::provider_group_rank(&providers[index].group_ids, &auth.effective_groups)
    });
    if ranked_providers.is_empty() {
        return Ok(Vec::new());
    }
    let catalog = state
        .request_config()
        .capabilities
        .get_or_try_init(|| state.model_capability_store.catalog())
        .await
        .map_err(|err| {
            AppError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "capability_store_error",
                err,
            )
        })?;
    let snapshot = Arc::new(RequestRoutingSnapshot {
        config: state.request_config().clone(),
        providers,
        catalog: Arc::clone(catalog),
    });
    let attempt_ctx = ProviderAttemptContext {
        urp,
        effective_groups: &auth.effective_groups,
        surface,
        snapshot: &snapshot,
    };
    let mut attempts = Vec::new();
    let mut tripped_channel_count = 0usize;
    for provider_index in ranked_providers {
        collect_provider_attempts(
            state,
            &attempt_ctx,
            provider_index,
            &mut attempts,
            &mut tripped_channel_count,
        )
        .await;
    }
    if attempts.is_empty() {
        return Ok(attempts);
    }

    // Counting is free, but uses the same group eligibility and multiplier cap.
    let allowed_attempts = if surface == RouteSurface::CountTokens {
        attempts
    } else {
        apply_pricing_and_group_ratios(state, &urp.model, attempts).await?
    };
    let has_multiple_targets = allowed_attempts.len() + tripped_channel_count > 1;
    apply_channel_affinity(state, urp, auth, allowed_attempts, has_multiple_targets).await
}

pub(super) fn affinity_key_for_request(
    urp: &RequestRoutingMeta,
    auth: &crate::auth::AuthResult,
) -> Option<(crate::monoize_routing::ChannelAffinityKey, String)> {
    let (tenant_prefix, tenant_id) = auth
        .api_key_id
        .as_deref()
        .map(|id| ("api_key:", id))
        .or_else(|| auth.user_id.as_deref().map(|id| ("user:", id)))?;
    let mut hasher = xxhash_rust::xxh3::Xxh3::new();
    hasher.update(b"v1|");
    hasher.update(tenant_prefix.as_bytes());
    hasher.update(tenant_id.as_bytes());
    hasher.update(b"|model:");
    hasher.update(urp.model.as_bytes());
    hasher.update(b"|");
    if let Some(value) = urp.affinity_explicit.as_deref() {
        hasher.update(b"explicit:");
        hasher.update(value.as_bytes());
    } else {
        hasher.update(b"prefix:");
        hasher.update(urp.affinity_prefix_hash.as_bytes());
    }
    let key = crate::monoize_routing::ChannelAffinityKey(hasher.digest128());
    let key_hash = format!("{:016x}", hasher.digest());
    Some((key, key_hash))
}

pub(super) async fn apply_channel_affinity(
    state: &AppState,
    urp: &RequestRoutingMeta,
    auth: &crate::auth::AuthResult,
    mut attempts: Vec<MonoizeAttempt>,
    has_multiple_targets: bool,
) -> AppResult<Vec<MonoizeAttempt>> {
    // When at most one target channel can ever serve this request, affinity
    // binding is a no-op; skip hashing, locking, and cache storage.
    if !has_multiple_targets && attempts.len() <= 1 {
        return Ok(attempts);
    }
    let Some((key, key_hash)) = affinity_key_for_request(urp, auth) else {
        return Ok(attempts);
    };
    let now = now_ts();
    let (binding, position) = {
        let mut guard = state.channel_affinity.lock().await;
        if !attempts
            .first()
            .is_some_and(|attempt| attempt.affinity_current(state))
        {
            return Ok(attempts);
        }
        let binding = guard.get(&key);
        let position = binding.and_then(|binding| {
            attempts.iter().position(|attempt| {
                attempt.provider_id.as_str() == binding.provider_id.as_ref()
                    && attempt.channel_id.as_str() == binding.channel_id.as_ref()
            })
        });
        if binding.is_some_and(|binding| {
            now >= binding.expires_at
                || position.is_some_and(|pos| {
                    let attempt = &attempts[pos];
                    !attempt.affinity_enabled
                        || now
                            >= channel_affinity_expires_at(
                                binding.last_used_at,
                                attempt.affinity_idle_ttl_seconds,
                            )
                })
        }) {
            guard.remove(&key);
            (None, None)
        } else {
            (binding.cloned(), position)
        }
    };
    let had_binding = binding.is_some();

    let mut bound_target = None;
    if let Some(binding) = binding {
        let target = format!("{}/{}", binding.provider_id, binding.channel_id);
        if let Some(pos) = position {
            let bound_attempt = &attempts[pos];
            let failback_delay =
                i64::try_from(bound_attempt.affinity_failback_delay_seconds).unwrap_or(i64::MAX);
            let failback_due = bound_attempt.affinity_failback_mode
                == crate::monoize_routing::AffinityFailbackMode::PreferHigherPriority
                && now.saturating_sub(binding.bound_at) >= failback_delay
                && attempts[..pos]
                    .iter()
                    .any(|attempt| attempt.provider_id.as_str() != binding.provider_id.as_ref());
            if !failback_due {
                attempts[..=pos].rotate_right(1);
                attempts[0].affinity_hit = Some(true);
            }
        }
        bound_target = Some(target);
    }

    let affinity_should_run =
        had_binding || attempts.iter().any(|attempt| attempt.affinity_enabled);
    if !affinity_should_run {
        return Ok(attempts);
    }
    for attempt in &mut attempts {
        attempt.affinity_key = Some(key);
        attempt.affinity_key_hash = Some(key_hash.clone());
        attempt.affinity_hit.get_or_insert(false);
        attempt.affinity_target = bound_target
            .clone()
            .or_else(|| Some(format!("{}/{}", attempt.provider_id, attempt.channel_id)));
    }

    Ok(attempts)
}

pub(super) fn insert_channel_affinity_with_limit(
    cache: &mut crate::monoize_routing::ChannelAffinityCache,
    key: crate::monoize_routing::ChannelAffinityKey,
    binding: crate::monoize_routing::ChannelAffinityBinding,
    limit: usize,
) {
    if !cache.contains_key(&key) && cache.len() >= limit {
        return;
    }
    cache.insert(key, binding);
}

fn channel_affinity_expires_at(now: i64, idle_ttl_seconds: u64) -> i64 {
    let idle_ttl_seconds = i64::try_from(idle_ttl_seconds).unwrap_or(i64::MAX);
    now.saturating_add(idle_ttl_seconds.max(1))
}

impl MonoizeAttempt {
    fn affinity_current(&self, state: &AppState) -> bool {
        state.affinity_generation.load(Ordering::Acquire)
            == self.snapshot.config.affinity_generation
            && state.routing_config_revision.load(Ordering::Acquire) == self.routing_config_revision
    }
}

pub(super) async fn refresh_channel_affinity(state: &AppState, attempt: &MonoizeAttempt) {
    let Some(key) = attempt.affinity_key else {
        return;
    };
    let mut guard = state.channel_affinity.lock().await;
    if !attempt.affinity_current(state) {
        return;
    }
    if !attempt.affinity_enabled {
        guard.remove(&key);
        return;
    }
    let now = now_ts();
    let expires_at = channel_affinity_expires_at(now, attempt.affinity_idle_ttl_seconds);
    if let Some(existing) = guard.get_mut(&key)
        && existing.provider_id.as_ref() == attempt.provider_id.as_str()
        && existing.channel_id.as_ref() == attempt.channel_id.as_str()
    {
        if attempt.affinity_hit != Some(true) {
            existing.bound_at = now;
        }
        existing.last_used_at = now;
        existing.expires_at = expires_at;
        return;
    }
    let limit = crate::monoize_routing::channel_affinity_max_entries();
    if !guard.contains_key(&key) && guard.len() >= limit {
        return;
    }
    let provider_id = guard.intern_id(&attempt.provider_id);
    let channel_id = guard.intern_id(&attempt.channel_id);
    insert_channel_affinity_with_limit(
        &mut guard,
        key,
        crate::monoize_routing::ChannelAffinityBinding {
            provider_id,
            channel_id,
            bound_at: now,
            last_used_at: now,
            expires_at,
        },
        limit,
    );
}

pub(super) async fn clear_channel_affinity(state: &AppState, attempt: &MonoizeAttempt) {
    let Some(key) = attempt.affinity_key else {
        return;
    };
    let mut guard = state.channel_affinity.lock().await;
    if attempt.affinity_current(state) {
        guard.remove(&key);
    }
}

struct ProviderAttemptContext<'a> {
    urp: &'a RequestRoutingMeta,
    effective_groups: &'a Option<Vec<String>>,
    surface: RouteSurface,
    snapshot: &'a Arc<RequestRoutingSnapshot>,
}

impl BreakerPolicy {
    fn resolve(
        state: &AppState,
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
            recovery_mode: channel_recovery_mode(state, api),
        }
    }
}

type ProviderOriginsMap<'a> = (HashMap<&'a str, String>, HashMap<String, Arc<[OriginPeer]>>);

fn collect_provider_origins<'a>(
    state: &AppState,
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

struct ChannelAttemptBuilder<'a> {
    state: &'a AppState,
    urp: &'a RequestRoutingMeta,
    provider_index: usize,
    snapshot: &'a Arc<RequestRoutingSnapshot>,
    provider_attempt_limit: Option<usize>,
    billing_group_id: Option<String>,
}

impl ChannelAttemptBuilder<'_> {
    fn build(
        &self,
        channel: &MonoizeChannel,
        origin_key: Option<String>,
        origin_peers: Option<Arc<[OriginPeer]>>,
    ) -> MonoizeAttempt {
        let model_entry = channel
            .models
            .get(&self.urp.model)
            .expect("eligible channel must retain its model entry");
        let (eff_type, chat_dialect, responses) = channel.effective_api_type(&self.urp.model);
        crate::error_sanitize::register_configured_url(&channel.base_url);
        if let Some(proxy_url) = channel.proxy_url.as_deref() {
            crate::error_sanitize::register_configured_url(proxy_url);
        }
        let p = &self.snapshot.providers[self.provider_index];
        let rt = &self.snapshot.config.runtime;
        MonoizeAttempt {
            priced_at: chrono::Utc::now(),
            search_context_size: None,
            explicit_cache: false,
            provider_id: p.id.clone(),
            provider_name: p.name.clone(),
            provider_type: eff_type,
            channel_id: channel.id.clone(),
            channel_name: channel.name.clone(),
            base_url: channel.base_url.clone(),
            api_key: channel.api_key.clone(),
            logical_model: self.urp.model.clone(),
            upstream_model: resolve_upstream_model(&self.urp.model, model_entry),
            model_multiplier: model_entry.multiplier,
            requested_service_tier: self.urp.requested_service_tier.clone(),
            requested_inference_geo: self.urp.requested_inference_geo.clone(),
            server_tool_usage_classes: self.urp.server_tool_usage_classes.clone(),
            provider_index: self.provider_index,
            breaker: BreakerPolicy::resolve(self.state, p, channel, eff_type),
            channel_max_retries: p.channel_max_retries,
            channel_retry_interval_ms: p.channel_retry_interval_ms.max(0) as u64,
            failure_classification_rules: rt.failure_classification_rules.clone(),
            circuit_breaker_enabled: p.circuit_breaker_enabled,
            per_model_circuit_break: p.per_model_circuit_break,
            provider_attempt_limit: self.provider_attempt_limit,
            request_timeout_ms: rt.request_timeout(p),
            extra_fields_whitelist: merge_extra_fields_whitelist(
                &rt.extra_fields_whitelist,
                &p.extra_fields_whitelist,
                eff_type,
            ),
            strip_cross_protocol_nested_extra: p
                .strip_cross_protocol_nested_extra
                .unwrap_or(rt.strip_cross_protocol_nested_extra),
            model_price: None,
            pricing_model_key: String::new(),
            allow_free_when_unpriced: p
                .allow_free_when_unpriced_override
                .unwrap_or(rt.allow_free_when_unpriced),
            allow_free_when_missing_usage: p
                .allow_free_when_missing_usage_override
                .unwrap_or(rt.allow_free_when_missing_usage),
            billing_group_id: self.billing_group_id.clone(),
            group_billing_ratio: Multiplier::ONE,
            affinity_key: None,
            affinity_key_hash: None,
            affinity_hit: None,
            affinity_target: None,
            affinity_enabled: channel
                .affinity_enabled_override
                .unwrap_or(rt.affinity_enabled),
            affinity_idle_ttl_seconds: channel
                .affinity_idle_ttl_seconds_override
                .unwrap_or(rt.affinity_idle_ttl_seconds)
                .max(1),
            affinity_failback_mode: channel
                .affinity_failback_mode_override
                .unwrap_or(rt.affinity_failback_mode),
            affinity_failback_delay_seconds: channel
                .affinity_failback_delay_seconds_override
                .unwrap_or(rt.affinity_failback_delay_seconds),
            routing_config_revision: self.snapshot.config.routing_revision,
            proxy_url: channel.proxy_url.clone(),
            extra_headers: channel.extra_headers.clone(),
            session_affinity_auto: effective_session_affinity_auto(
                &channel.base_url,
                channel.session_affinity_auto,
            ),
            websocket_supported: effective_websocket_supported(self.state, channel),
            responses,
            chat_dialect: chat_dialect.unwrap_or(urp::encode::openai_chat::ChatDialect::Generic),
            channel_capability_patch: channel.model_capability_patch(&self.urp.model),
            snapshot: Arc::clone(self.snapshot),
            capabilities: OnceLock::new(),
            client_session_id: None,
            derived_session_affinity: None,
            session_affinity_value: None,
            client_anthropic_headers: Default::default(),
            origin_key,
            origin_peers,
        }
    }
}

async fn collect_provider_attempts(
    state: &AppState,
    ctx: &ProviderAttemptContext<'_>,
    provider_index: usize,
    out: &mut Vec<MonoizeAttempt>,
    tripped_channel_count: &mut usize,
) {
    let &ProviderAttemptContext {
        urp,
        effective_groups,
        surface,
        snapshot,
    } = ctx;
    let provider = &snapshot.providers[provider_index];
    if !provider.enabled
        || !crate::users::is_provider_group_eligible(&provider.group_ids, effective_groups)
    {
        return;
    }
    let supporting_channels = provider
        .channels
        .iter()
        .filter(|channel| {
            channel.models.get(&urp.model).is_some_and(|entry| {
                urp.max_multiplier
                    .is_none_or(|maximum| entry.multiplier <= maximum)
            })
        })
        // AT-4: filter before the Provider attempt limit so Channels of the
        // other surface never consume attempt slots.
        .filter(|channel| surface.admits(channel.effective_api_type(&urp.model).0));
    let (mut channels, tripped) = filter_eligible_channels(
        state,
        supporting_channels,
        provider.circuit_breaker_enabled,
        provider
            .per_model_circuit_break
            .then_some(urp.model.as_str()),
    )
    .await;
    *tripped_channel_count += tripped;
    if channels.is_empty() {
        return;
    }

    weighted_shuffle_channels(&mut channels);
    let provider_attempt_limit =
        (provider.max_retries != -1).then(|| provider.max_retries.max(0) as usize + 1);
    // MP-G1: the billing group is the group actually used for routing.
    // The provider is group-eligible here, so the rank indexes into
    // `effective_groups`.
    let billing_group_id = effective_groups.as_ref().and_then(|groups| {
        groups
            .get(crate::users::provider_group_rank(
                &provider.group_ids,
                effective_groups,
            ))
            .cloned()
    });
    let (mut channel_origins, origin_peers) = collect_provider_origins(state, provider, &urp.model);
    let builder = ChannelAttemptBuilder {
        state,
        urp,
        provider_index,
        snapshot,
        provider_attempt_limit,
        billing_group_id,
    };
    for channel in channels {
        let origin_key = channel_origins.remove(channel.id.as_str());
        let peers = origin_key
            .as_ref()
            .and_then(|origin| origin_peers.get(origin))
            .cloned();
        out.push(builder.build(channel, origin_key, peers));
    }
}

/// CM-AFF-0: a null setting enables affinity for Cloudflare Workers AI and
/// OpenCode Zen/Go URLs.
pub(super) fn effective_session_affinity_auto(base_url: &str, configured: Option<bool>) -> bool {
    configured.unwrap_or_else(|| crate::monoize_routing::default_session_affinity_auto(base_url))
}

pub(crate) fn effective_websocket_supported(
    state: &AppState,
    channel: &crate::monoize_routing::MonoizeChannel,
) -> Option<bool> {
    channel.websocket_supported.or_else(|| {
        state
            .websocket_supported_overlay
            .get(&channel.id)
            .map(|value| *value)
    })
}

pub(super) async fn remember_websocket_supported(
    state: &AppState,
    attempt: &mut MonoizeAttempt,
    supported: bool,
) {
    if attempt.websocket_supported.is_some() {
        return;
    }
    if state.node.is_replica() {
        let remembered = *state
            .websocket_supported_overlay
            .entry(attempt.channel_id.clone())
            .or_insert(supported);
        attempt.websocket_supported = Some(remembered);
        return;
    }
    match state
        .monoize_store
        .remember_channel_websocket_supported(&attempt.channel_id, supported)
        .await
    {
        Ok(true) => {
            let _health = state.channel_health.lock().await;
            let previous = state
                .routing_config_revision
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            if attempt.routing_config_revision == previous {
                attempt.routing_config_revision = previous + 1;
            }
            attempt.websocket_supported = Some(supported);
        }
        Ok(false) => {
            attempt.websocket_supported = Some(supported);
        }
        Err(err) => {
            tracing::warn!(
                channel_id = %attempt.channel_id,
                error = %err,
                "failed to persist channel websocket_supported"
            );
            attempt.websocket_supported = Some(supported);
        }
    }
}

/// CM-AFF-1a/1b/2: stamp every freshly built attempt with the client header,
/// decoded-body conversation identifier, and `mono-*` fallback digest.
pub(super) fn attach_client_session_id(
    attempts: &mut [MonoizeAttempt],
    client_session_id: Option<String>,
    req: Option<&urp::UrpRequest>,
) {
    let client_session_id = client_session_id.or_else(|| {
        req.and_then(super::helpers::stable_session_affinity_raw)
            .as_deref()
            .map(sanitize_session_affinity)
            .filter(|value| !value.is_empty())
    });
    let derived = req
        .filter(|_| {
            client_session_id.is_none()
                && attempts.iter().any(|attempt| {
                    attempt.session_affinity_auto
                        && extra_session_cache_header_value(attempt.extra_headers.as_ref())
                            .is_none()
                })
        })
        .map(derive_session_affinity_from_urp);
    let anthropic_headers = req
        .map(|req| req.context.anthropic_client_headers.clone())
        .unwrap_or_default();
    for attempt in attempts {
        attempt.client_anthropic_headers = anthropic_headers.clone();
        attempt.client_session_id = client_session_id.clone();
        attempt.derived_session_affinity = derived.clone();
    }
}

pub(crate) fn resolve_upstream_model(
    requested_model: &str,
    model_entry: &crate::monoize_routing::MonoizeModelEntry,
) -> String {
    model_entry
        .redirect
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(|v| v.to_string())
        .unwrap_or_else(|| requested_model.to_string())
}

async fn filter_eligible_channels<'a>(
    state: &AppState,
    channels: impl Iterator<Item = &'a MonoizeChannel>,
    circuit_breaker_enabled: bool,
    model: Option<&str>,
) -> (Vec<&'a MonoizeChannel>, usize) {
    let enabled_channels = channels.filter(|channel| channel.enabled && channel.weight > 0);
    if !circuit_breaker_enabled {
        return (enabled_channels.collect(), 0);
    }
    let health = state.channel_health.lock().await;
    let now = now_ts();
    let mut eligible = Vec::new();
    let mut tripped = 0usize;
    for channel in enabled_channels {
        let allowed = if let Some(model) = model {
            channel_health_allows_routing(&health, &health_key(&channel.id, Some(model)), now)
        } else {
            channel_health_allows_routing(&health, &channel.id, now)
        };
        if allowed {
            eligible.push(channel);
        } else {
            tripped += 1;
        }
    }
    (eligible, tripped)
}

fn attempt_health_model(attempt: &MonoizeAttempt) -> Option<&str> {
    attempt
        .per_model_circuit_break
        .then_some(attempt.logical_model.as_str())
}

pub(super) async fn is_attempt_channel_healthy(state: &AppState, attempt: &MonoizeAttempt) -> bool {
    if !attempt.circuit_breaker_enabled {
        return true;
    }
    let health = state.channel_health.lock().await;
    let now = now_ts();
    if let Some(model) = attempt_health_model(attempt) {
        channel_health_allows_routing(&health, &health_key(&attempt.channel_id, Some(model)), now)
    } else {
        channel_health_allows_routing(&health, &attempt.channel_id, now)
    }
}

fn channel_health_allows_routing(
    health: &HashMap<String, ChannelHealthState>,
    key: &str,
    now: i64,
) -> bool {
    health.get(key).map_or_else(
        || health.len() < crate::monoize_routing::channel_health_max_entries(),
        |entry| !entry.is_unhealthy(now),
    )
}

fn weighted_shuffle_channels(channels: &mut [&MonoizeChannel]) {
    let mut total_weight = channels.iter().map(|channel| channel.weight as u64).sum();
    for start in 0..channels.len().saturating_sub(1) {
        let mut target = random_u64(total_weight);
        let offset = channels[start..]
            .iter()
            .position(|channel| {
                let weight = channel.weight as u64;
                if target < weight {
                    true
                } else {
                    target -= weight;
                    false
                }
            })
            .expect("positive candidate weights must cover the random target");
        channels.swap(start, start + offset);
        total_weight -= channels[start].weight as u64;
    }
}

pub(super) fn random_u64(bound: u64) -> u64 {
    if bound <= 1 {
        return 0;
    }
    // Rejection sampling to avoid modulo bias
    let limit = u64::MAX - (u64::MAX % bound);
    loop {
        let sample = uuid::Uuid::new_v4().as_u128() as u64;
        if sample < limit {
            return sample % bound;
        }
    }
}

pub(super) fn build_channel_provider_config(attempt: &MonoizeAttempt) -> ProviderConfig {
    build_upstream_provider_config(
        attempt.provider_type,
        &attempt.provider_id,
        &attempt.channel_id,
        &attempt.base_url,
    )
}

pub(super) fn build_upstream_provider_config(
    provider_type: ProviderType,
    provider_id: &str,
    channel_id: &str,
    base_url: &str,
) -> ProviderConfig {
    let (auth_type, header_name, query_name) = match provider_type {
        ProviderType::Gemini => (
            ProviderAuthType::Header,
            Some("x-goog-api-key".to_string()),
            None,
        ),
        ProviderType::Messages => (
            ProviderAuthType::Header,
            Some("x-api-key".to_string()),
            None,
        ),
        _ => (ProviderAuthType::Bearer, None, None),
    };
    ProviderConfig {
        id: format!("{provider_id}_{channel_id}"),
        provider_type,
        base_url: Some(base_url.to_owned()),
        auth: Some(ProviderAuthConfig {
            auth_type,
            value: String::new(),
            header_name,
            query_name,
        }),
    }
}

/// SAN-7: the operator-facing internal detail keeps the attempt count and the
/// unmasked internal error of the final attempt for request-log persistence.
pub(super) fn build_exhausted_error_detail(model: &str, tried: &[TriedProvider]) -> String {
    if tried.is_empty() {
        return format!("No available upstream provider for model: {model}");
    }
    let last_error = &tried[tried.len() - 1].error;
    format!(
        "All {n} upstream attempt(s) failed for model: {model}. Last error: {last_error}",
        n = tried.len(),
    )
}

/// RTA-8 `type` for a final attempt that reported no upstream type.
pub(super) fn openai_error_type_for_status(status: StatusCode) -> &'static str {
    match status.as_u16() {
        401 => "authentication_error",
        403 => "permission_error",
        404 => "not_found_error",
        429 => "rate_limit_error",
        400..=499 => "invalid_request_error",
        _ => "server_error",
    }
}

/// RTA-8: the native error of the final failed attempt. SAN-6: its message is
/// the attempt's client text; the wrapper text stays in `internal_message`.
pub(super) fn build_exhausted_upstream_error(model: &str, tried: &[TriedProvider]) -> AppError {
    let Some(last) = tried.last() else {
        let message = build_exhausted_error_detail(model, tried);
        return AppError::new(StatusCode::BAD_GATEWAY, "upstream_error", message.clone())
            .with_type(openai_error_type_for_status(StatusCode::BAD_GATEWAY))
            .with_internal_message(message);
    };
    let code = last
        .upstream_code
        .as_deref()
        .filter(|code| !code.is_empty())
        .unwrap_or("upstream_error");
    if last.target_capability {
        let status = last
            .upstream_status
            .and_then(|status| StatusCode::from_u16(status).ok())
            .unwrap_or(StatusCode::BAD_REQUEST);
        return AppError::new(status, code, last.client_error.clone())
            .with_internal_message(build_exhausted_error_detail(model, tried));
    }
    if let Some(upstream_status @ (401 | 403 | 407)) = last.upstream_status {
        let mut err = AppError::new(
            StatusCode::BAD_GATEWAY,
            "upstream_error",
            last.client_error.clone(),
        )
        .with_internal_message(build_exhausted_error_detail(model, tried))
        .with_type(openai_error_type_for_status(StatusCode::BAD_GATEWAY));
        err.credential_failure = Some(crate::error::CredentialFailure {
            upstream_status,
            upstream_code: last.reported_upstream_code.clone(),
        });
        return err;
    }
    let signature_invalid = code == "thinking_signature_invalid";
    let final_status = last
        .upstream_status
        .and_then(|status| StatusCode::from_u16(status).ok());
    let status = if signature_invalid {
        final_status
            .filter(StatusCode::is_client_error)
            .unwrap_or(StatusCode::BAD_REQUEST)
    } else {
        final_status
            .filter(|status| status.is_client_error() || status.is_server_error())
            .unwrap_or(StatusCode::BAD_GATEWAY)
    };
    let internal_message = if signature_invalid {
        last.error.clone()
    } else {
        build_exhausted_error_detail(model, tried)
    };
    let error_type = last
        .upstream_type
        .as_deref()
        .filter(|error_type| !error_type.is_empty())
        .unwrap_or_else(|| openai_error_type_for_status(status))
        .to_string();
    let mut err = AppError::new(status, code, last.client_error.clone())
        .with_internal_message(internal_message)
        .with_type(error_type);
    err.param = last.upstream_param.clone();
    err.upstream_status = last.upstream_status;
    err.upstream_code = last.upstream_code.clone();
    err.upstream_type = last.upstream_type.clone();
    err.upstream_param = last.upstream_param.clone();
    err
}

fn status_allows_same_channel_retry(status: StatusCode) -> bool {
    status == StatusCode::REQUEST_TIMEOUT
        || status == StatusCode::TOO_MANY_REQUESTS
        || status.is_server_error()
}

pub(super) fn classify_retryable_failure(err: &UpstreamCallError) -> Option<RetryableFailureClass> {
    let network = matches!(err.kind, UpstreamErrorKind::Network);
    (network || err.status.is_some_and(status_allows_same_channel_retry)).then(|| {
        classify_channel_health_failure(
            err.status.map(|status| status.as_u16()),
            err.code.as_deref(),
            err.error_type.as_deref(),
        )
        .unwrap_or(RetryableFailureClass::Transient)
    })
}

pub(super) fn classify_retryable_app_failure(err: &AppError) -> Option<RetryableFailureClass> {
    // Only an upstream status, not the local wrapper status, can authorize another dispatch.
    let status = StatusCode::from_u16(err.upstream_status?).ok()?;
    status_allows_same_channel_retry(status).then(|| {
        classify_channel_health_failure(
            err.upstream_status,
            err.upstream_code.as_deref(),
            err.upstream_type.as_deref(),
        )
        .unwrap_or(RetryableFailureClass::Transient)
    })
}

pub(crate) fn classify_channel_health_failure(
    http_status: Option<u16>,
    error_code: Option<&str>,
    error_type: Option<&str>,
) -> Option<RetryableFailureClass> {
    let signals = [error_code.map(str::trim), error_type.map(str::trim)];
    let has_signal = |expected: &[&str]| {
        signals.iter().flatten().any(|signal| {
            expected
                .iter()
                .any(|value| signal.eq_ignore_ascii_case(value))
        })
    };

    if has_signal(&[
        "insufficient_quota",
        "credit_balance_exhausted",
        "credit_balance_too_low",
        "insufficient_balance",
        "billing_hard_limit_reached",
    ]) {
        return Some(RetryableFailureClass::Persistent);
    }

    if http_status == Some(StatusCode::TOO_MANY_REQUESTS.as_u16()) {
        return Some(RetryableFailureClass::RateLimited);
    }

    if matches!(
        http_status,
        Some(401 | 402 | 403 | 404 | 405 | 407 | 410 | 415 | 426 | 451)
    ) {
        return Some(RetryableFailureClass::Persistent);
    }

    if has_signal(&[
        "rate_limit_error",
        "rate_limit_exceeded",
        "too_many_requests",
    ]) {
        return Some(RetryableFailureClass::RateLimited);
    }

    if has_signal(&[
        "account_deactivated",
        "account_suspended",
        "authentication_error",
        "deployment_not_found",
        "invalid_api_key",
        "model_not_found",
        "model_not_supported",
        "no_available_account",
        "permission_denied",
        "quota_exceeded",
        "unsupported_model",
    ]) {
        return Some(RetryableFailureClass::Persistent);
    }

    // Collected streams report adapter codes, not a failed HTTP status. This
    // classification affects health only, never retries or shared-origin skips.
    if http_status == Some(StatusCode::REQUEST_TIMEOUT.as_u16())
        || http_status.is_some_and(|status| (500..600).contains(&status))
        || (http_status.is_none()
            && has_signal(&[
                "upstream_idle_timeout",
                "upstream_stream_error",
                "upstream_stream_missing_terminal",
                "upstream_stream_decode_failed",
            ]))
        || has_signal(&[
            "overloaded_error",
            "server_error",
            "service_unavailable",
            "temporarily_unavailable",
        ])
    {
        return Some(RetryableFailureClass::Transient);
    }

    None
}

/// RTA-6/AFF-9: applies one failed upstream attempt to Channel health and the
/// affinity binding. Only a shared-origin blast affects the peer Channels.
pub(super) async fn record_channel_failure(
    state: &AppState,
    attempt: &MonoizeAttempt,
    failure_class: RetryableFailureClass,
    shared_origin_blast: bool,
    retry_after_seconds: Option<u16>,
) {
    let unhealthy = record_passive_samples(
        state,
        attempt,
        failure_class,
        retry_after_seconds,
        shared_origin_blast,
    )
    .await;
    if attempt.affinity_hit == Some(true) && !shared_origin_blast && unhealthy {
        clear_channel_affinity(state, attempt).await;
    }
}

/// STRM-4 + STRM-4a: apply one breaker-relevant terminal failure that occurs
/// after the first downstream byte. Mid-stream failures never blast
/// shared-origin peers. The affinity binding is cleared only when the serving
/// attempt is the bound target and the failure tripped the breaker.
pub(super) async fn record_midstream_terminal_failure(
    state: &AppState,
    attempt: &MonoizeAttempt,
    failure_class: RetryableFailureClass,
) {
    let unhealthy = record_passive_samples(state, attempt, failure_class, None, false).await;
    if attempt.affinity_hit == Some(true) && unhealthy {
        clear_channel_affinity(state, attempt).await;
    }
}

/// STRM-4: only upstream-side adapter failures (idle timeout, malformed
/// upstream stream, connection loss, missing terminal) count as breaker-
/// relevant terminal failures. Internal transform/encode errors do not
/// penalize the Channel.
pub(super) fn is_upstream_adapter_failure(err: &AppError) -> bool {
    err.code.starts_with("upstream_")
}

pub(super) fn prune_passive_failure_timestamps(
    failure_timestamps: &mut std::collections::VecDeque<i64>,
    now_ts: i64,
    window_seconds: u64,
) {
    let window_seconds = i64::try_from(window_seconds).unwrap_or(i64::MAX);
    let cutoff = now_ts.saturating_sub(window_seconds);
    while let Some(front) = failure_timestamps.front() {
        if *front < cutoff {
            let _ = failure_timestamps.pop_front();
        } else {
            break;
        }
    }
}

pub(super) async fn mark_channel_success(state: &AppState, attempt: &MonoizeAttempt) {
    if !attempt.circuit_breaker_enabled {
        return;
    }
    let mut health = state.channel_health.lock().await;
    if state.routing_config_revision.load(Ordering::Acquire) != attempt.routing_config_revision {
        return;
    }
    let key = health_key(&attempt.channel_id, attempt_health_model(attempt));
    if !crate::monoize_routing::prepare_channel_health_insert(&mut health, &key) {
        return;
    }
    let entry = health.entry(key).or_default();
    let now = now_ts();
    let was_unhealthy = entry.is_unhealthy(now);
    entry.mark_success(now);
    prune_passive_failure_timestamps(
        &mut entry.passive_failure_timestamps,
        now,
        attempt.breaker.passive_window_seconds,
    );
    if was_unhealthy {
        tracing::info!(channel_id = %attempt.channel_id, "channel recovered to healthy after success");
    }
}

struct PassiveSample {
    now: i64,
    failure_class: RetryableFailureClass,
    retry_after_seconds: Option<u16>,
}

async fn record_passive_samples(
    state: &AppState,
    attempt: &MonoizeAttempt,
    failure_class: RetryableFailureClass,
    retry_after_seconds: Option<u16>,
    blast: bool,
) -> bool {
    if !attempt.circuit_breaker_enabled {
        return false;
    }
    let mut health = state.channel_health.lock().await;
    if state.routing_config_revision.load(Ordering::Acquire) != attempt.routing_config_revision {
        return false;
    }
    let sample = PassiveSample {
        now: now_ts(),
        failure_class,
        retry_after_seconds,
    };
    let unhealthy = apply_retryable_failure_to_channel(&mut health, attempt, &sample, None);
    if blast && let Some(peers) = &attempt.origin_peers {
        for peer in peers
            .iter()
            .filter(|peer| peer.channel_id != attempt.channel_id)
        {
            apply_retryable_failure_to_channel(&mut health, attempt, &sample, Some(peer));
        }
        tracing::info!(
            channel_id = %attempt.channel_id,
            origin_key = attempt.origin_key.as_deref().unwrap_or(""),
            peer_count = peers.len() - 1,
            "shared-origin blast applied to same-base-url channels"
        );
    }
    unhealthy
}

fn apply_retryable_failure_to_channel(
    health: &mut HashMap<String, ChannelHealthState>,
    attempt: &MonoizeAttempt,
    sample: &PassiveSample,
    peer: Option<&OriginPeer>,
) -> bool {
    let channel_id = peer.map_or(attempt.channel_id.as_str(), |peer| peer.channel_id.as_str());
    let breaker = peer.map_or(attempt.breaker, |peer| peer.breaker);
    let key = health_key(channel_id, attempt_health_model(attempt));
    if !crate::monoize_routing::prepare_channel_health_insert(health, &key) {
        return false;
    }
    let entry = health.entry(key).or_default();
    prune_passive_failure_timestamps(
        &mut entry.passive_failure_timestamps,
        sample.now,
        breaker.passive_window_seconds,
    );
    let failure_threshold = crate::monoize_routing::effective_passive_failure_threshold(
        breaker.passive_failure_count_threshold,
    );
    let samples = &mut entry.passive_failure_timestamps;
    if samples.len() > failure_threshold {
        samples.drain(..samples.len() - failure_threshold);
    }
    if samples.len() < failure_threshold {
        samples.push_back(sample.now);
    }
    if entry.is_unhealthy(sample.now) {
        return true;
    }
    let failure_samples = entry.passive_failure_timestamps.len();
    if sample.failure_class != RetryableFailureClass::Persistent
        && failure_samples < failure_threshold
    {
        return false;
    }
    let mode = breaker.recovery_mode;
    let wait = entry.trip(
        sample.now,
        mode,
        mode.ordinary_wait(breaker.probe_interval, breaker.passive_cooldown_seconds),
        breaker.rate_limit_wait,
        sample.failure_class == RetryableFailureClass::RateLimited,
        sample.retry_after_seconds,
    );
    if peer.is_none() {
        tracing::info!(
            channel_id = %channel_id,
            failure_class = ?sample.failure_class,
            failed_samples = failure_samples,
            recovery_wait_seconds = wait,
            "channel marked unhealthy after passive breaker failure"
        );
    }
    true
}
pub(super) fn upstream_error_to_app(
    mut err: UpstreamCallError,
    mask_sensitive_info: bool,
) -> AppError {
    let status = err.status.unwrap_or(StatusCode::BAD_GATEWAY);
    let failure_response = err.failure_response();
    // SAN-3: the raw unmasked upstream detail (transport text with the full
    // upstream URL, raw unparsed error bodies) exists in the server log only.
    tracing::warn!(status = %status, upstream_error = %err.message, "upstream request failed");
    // SAN-1 when masking is enabled; SAN-CFG5 items 1-4 when the admin
    // disabled `monoize_mask_sensitive_info`.
    let client_message = match err.source {
        upstream::UpstreamErrorSource::Transport if mask_sensitive_info => {
            "failed to request upstream".to_string()
        }
        upstream::UpstreamErrorSource::UnparsedBody if mask_sensitive_info => {
            format!("upstream status {status}")
        }
        upstream::UpstreamErrorSource::EmptyBody => format!("upstream status {status}"),
        upstream::UpstreamErrorSource::Transport | upstream::UpstreamErrorSource::UnparsedBody => {
            format!(
                "upstream status {status}: {}",
                crate::error_sanitize::truncate_error_detail(&err.message)
            )
        }
        upstream::UpstreamErrorSource::StructuredBody => {
            crate::error_sanitize::maybe_mask_sensitive_text(&err.message, mask_sensitive_info)
        }
        upstream::UpstreamErrorSource::Internal => {
            format!(
                "upstream status {status}: {}",
                crate::error_sanitize::maybe_mask_sensitive_text(&err.message, mask_sensitive_info)
            )
        }
    };
    // SAN-2: unmasked, TRUNC-bounded detail for request-log persistence.
    // Admins read it verbatim; non-admin dashboard reads mask it at read
    // time (SAN-13/SAN-14).
    let internal_message = format!(
        "upstream status {status}: {}",
        crate::error_sanitize::truncate_error_detail(&err.message)
    );
    let forwarded_headers = err.take_forwarded_headers();
    let mut app_err = AppError::new(status, "upstream_error", client_message)
        .with_internal_message(internal_message)
        .with_upstream_error(
            err.status,
            err.code,
            err.error_type.clone(),
            err.param.clone(),
        );
    if let Some(error_type) = err.error_type {
        app_err = app_err.with_type(error_type);
    }
    if let Some(param) = err.param {
        app_err = app_err.with_param(param);
    }
    app_err.forwarded_headers = forwarded_headers;
    failure_response.apply(&mut app_err);
    app_err.reported_error = err.reported_error;
    app_err
}

pub(super) fn openai_error_json(err: &AppError) -> Value {
    let mut error = json!({
        "message": err.message,
        "type": err.error_type,
        "code": err.upstream_code.as_ref().unwrap_or(&err.code),
        "param": err.param,
    });
    if let Some(failure) = &err.credential_failure {
        failure.insert_into(&mut error);
    }
    json!({ "error": error })
}

/// SE1c: the native Messages `error.type` of an error.
pub(super) fn anthropic_error_type(err: &AppError) -> String {
    const NATIVE: [&str; 11] = [
        "invalid_request_error",
        "authentication_error",
        "billing_error",
        "permission_error",
        "not_found_error",
        "conflict_error",
        "request_too_large",
        "rate_limit_error",
        "api_error",
        "timeout_error",
        "overloaded_error",
    ];
    // `AppError::new` defaults `error_type` to `invalid_request_error`, which
    // says nothing about a local 401 or 403.
    let local = (err.error_type != "invalid_request_error").then_some(err.error_type.as_str());
    if let Some(error_type) = err
        .upstream_type
        .as_deref()
        .or(local)
        .filter(|error_type| NATIVE.contains(error_type))
    {
        return error_type.to_string();
    }
    match err.status.as_u16() {
        401 => "authentication_error",
        402 => "billing_error",
        403 => "permission_error",
        404 => "not_found_error",
        409 => "conflict_error",
        413 => "request_too_large",
        429 => "rate_limit_error",
        504 => "timeout_error",
        529 => "overloaded_error",
        400..=499 => "invalid_request_error",
        _ => "api_error",
    }
    .to_string()
}

/// SE1, SE1b: the native Messages error body.
pub(super) fn anthropic_error_json(err: &AppError, request_id: &str) -> Value {
    let mut error = json!({
        "type": anthropic_error_type(err),
        "message": err.message,
    });
    if let Some(failure) = &err.credential_failure {
        failure.insert_into(&mut error);
    }
    json!({
        "type": "error",
        "error": error,
        "request_id": request_id,
    })
}

pub(super) fn responses_stream_error_json(seq: u64, err: &AppError) -> Value {
    let status = err.upstream_status.unwrap_or(err.status.as_u16());
    let code = err.upstream_code.as_deref().unwrap_or_else(|| {
        if (500..=599).contains(&status) {
            "server_error"
        } else {
            &err.code
        }
    });
    let mut event = json!({
        "type": "error",
        "sequence_number": seq,
        "code": code,
        "message": err.message,
        "param": err.upstream_param.as_ref().or(err.param.as_ref()),
    });
    if let Some(failure) = &err.credential_failure {
        failure.insert_into(&mut event);
    }
    event
}

pub(crate) fn merge_extra_fields_whitelist(
    global: &std::collections::HashMap<String, Vec<String>>,
    provider_override: &Option<Vec<String>>,
    effective_type: ProviderType,
) -> Vec<String> {
    let global_for_type = global.get(effective_type.as_str());
    match (global_for_type, provider_override) {
        (None, None) => Vec::new(),
        (Some(g), None) => g.clone(),
        (None, Some(p)) => p.clone(),
        (Some(g), Some(p)) => g.iter().chain(p).cloned().collect(),
    }
}
