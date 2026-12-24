use super::*;

pub(in crate::handlers) async fn request_catalog(
    state: &AppState,
) -> AppResult<&crate::monoize_routing::RoutingCatalog> {
    state
        .request_routes()
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "provider_store_error", e))
}

pub(in crate::handlers) async fn filter_effective_groups_by_max_multiplier(
    state: &AppState,
    effective_groups: &Option<Vec<String>>,
    max_multiplier: Option<Multiplier>,
) -> AppResult<Option<Vec<String>>> {
    match (effective_groups, max_multiplier) {
        (Some(groups), Some(maximum)) => {
            let group_ratios = state
                .request_config()
                .group_ratios
                .get_or_try_init(|| state.group_billing_ratios())
                .await
                .map_err(|e| {
                    AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e)
                })?;
            Ok(Some(
                groups
                    .iter()
                    .filter(|group_id| {
                        group_ratios
                            .get(group_id.as_str())
                            .and_then(|raw| Multiplier::parse(raw).ok())
                            .unwrap_or(Multiplier::ONE)
                            <= maximum
                    })
                    .cloned()
                    .collect(),
            ))
        }
        (groups, _) => Ok(groups.clone()),
    }
}

pub(in crate::handlers) fn resolve_max_multiplier_header(
    headers: &HeaderMap,
    auth: &crate::auth::AuthResult,
) -> Option<Multiplier> {
    effective_max_multiplier(auth.max_multiplier, parse_max_multiplier_header(headers))
}

pub(in crate::handlers) fn effective_max_multiplier(
    ceiling: Option<Multiplier>,
    requested: Option<Multiplier>,
) -> Option<Multiplier> {
    match (ceiling, requested) {
        (Some(c), Some(r)) => Some(r.min(c)),
        (Some(c), None) => Some(c),
        (None, Some(r)) => Some(r),
        (None, None) => None,
    }
}

pub(in crate::handlers) fn extract_client_ip(headers: &HeaderMap) -> Option<String> {
    crate::client_ip::canonical_client_ip_from_headers(headers).map(|address| address.to_string())
}

/// Reject the request if the API key has an IP whitelist and the client IP is not in it.
pub(in crate::handlers) fn check_ip_whitelist(
    auth: &crate::auth::AuthResult,
    headers: &HeaderMap,
) -> AppResult<()> {
    if auth.ip_whitelist.is_empty() {
        return Ok(());
    }
    let client_ip = crate::client_ip::canonical_client_ip_from_headers(headers);
    let allowed = client_ip.is_some_and(|client_ip| {
        auth.ip_whitelist.iter().any(|entry| {
            entry
                .parse::<std::net::IpAddr>()
                .is_ok_and(|allowed| allowed == client_ip)
                || entry
                    .parse::<ipnet::IpNet>()
                    .is_ok_and(|network| network.contains(&client_ip))
        })
    });
    if !allowed {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "ip_not_allowed",
            "client IP is not in the API key whitelist",
        ));
    }
    Ok(())
}

pub(in crate::handlers) fn extract_request_id(headers: &HeaderMap) -> Option<String> {
    headers
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
}

/// CM-AFF-1a: read the client-supplied session-affinity value. Underscore and
/// hyphenated aliases are both accepted because some reverse proxies drop
/// header names that contain `_`. OpenCode clients send `x-opencode-session`.
/// Values are sanitized per the shared affinity sanitizer; an empty result
/// means "absent".
pub(in crate::handlers) fn extract_client_session_id(headers: &HeaderMap) -> Option<String> {
    for name in [
        "session_id",
        "session-id",
        "x-session-id",
        "x-opencode-session",
        "x-session-affinity",
    ] {
        if let Some(raw) = headers.get(name).and_then(|value| value.to_str().ok()) {
            let sanitized = crate::handlers::routing::sanitize_session_affinity(raw);
            if !sanitized.is_empty() {
                return Some(sanitized);
            }
        }
    }
    None
}

pub(in crate::handlers) fn build_routing_stub(
    req: &urp::Request,
    max_multiplier: Option<Multiplier>,
) -> RequestRoutingMeta {
    let mut routing = request_routing_meta(req, max_multiplier);
    routing.affinity_explicit = stable_affinity_field(req);
    if routing.affinity_explicit.is_none() {
        routing.affinity_prefix_hash = affinity_prefix_hash(req);
    }
    routing
}

fn request_routing_meta(
    req: &urp::Request,
    max_multiplier: Option<Multiplier>,
) -> RequestRoutingMeta {
    RequestRoutingMeta {
        requested_service: req.service.clone(),
        model: req.model.clone(),
        max_multiplier,
        requested_tools: crate::settlement::requested_tools(req),
        affinity_explicit: None,
        affinity_prefix_hash: String::new(),
        responses_ws_policy: ResponsesWsRoutePolicy::None,
    }
}

/// The named-stream route policy of a downstream Responses WebSocket turn. A
/// `force_named` API key restricts every turn; an `auto` key restricts named lanes only.
pub(in crate::handlers) fn responses_ws_route_policy(
    turn: Option<&crate::upstream_websocket::ResponsesWsTurn>,
) -> ResponsesWsRoutePolicy {
    match turn {
        Some(turn) if turn.force_named => ResponsesWsRoutePolicy::ForceNamed,
        Some(turn) if turn.downstream_stream_id.is_some() => ResponsesWsRoutePolicy::AutoNamed,
        _ => ResponsesWsRoutePolicy::None,
    }
}

pub(in crate::handlers) fn build_embeddings_routing_stub(
    model: &str,
    max_multiplier: Option<Multiplier>,
    service_tier: Option<&Value>,
) -> RequestRoutingMeta {
    RequestRoutingMeta {
        requested_service: urp::Service {
            tier: service_tier
                .and_then(Value::as_str)
                .map(|name| urp::Tier::read(urp::Protocol::ChatCompletion, name)),
            ..Default::default()
        },
        model: model.to_string(),
        max_multiplier,
        requested_tools: Vec::new(),
        affinity_explicit: None,
        affinity_prefix_hash: short_xxh3_hex(model),
        responses_ws_policy: ResponsesWsRoutePolicy::None,
    }
}

pub(in crate::handlers) fn is_valid_embeddings_input(input: &Value) -> bool {
    if input.as_str().is_some() {
        return true;
    }
    input
        .as_array()
        .is_some_and(|arr| arr.iter().all(|item| item.as_str().is_some()))
}
