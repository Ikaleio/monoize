use super::*;

pub(in crate::handlers) fn decode_urp_body(
    protocol: DownstreamProtocol,
    body: &Value,
) -> AppResult<urp::UrpRequest> {
    let decoded = match protocol {
        DownstreamProtocol::Responses => urp::decode::openai_responses::decode_request(body),
        DownstreamProtocol::ChatCompletions => urp::decode::openai_chat::decode_request(body),
        DownstreamProtocol::AnthropicMessages => urp::decode::anthropic::decode_request(body),
        DownstreamProtocol::Gemini => urp::decode::gemini::decode_request(body),
    };
    decoded.map_err(|e| AppError::new(StatusCode::BAD_REQUEST, "invalid_request", e))
}

pub(in crate::handlers) fn decode_urp_body_owned(
    protocol: DownstreamProtocol,
    body: Value,
) -> AppResult<urp::UrpRequest> {
    let decoded = match protocol {
        DownstreamProtocol::Responses => urp::decode::openai_responses::decode_request_owned(body),
        DownstreamProtocol::ChatCompletions => urp::decode::openai_chat::decode_request_owned(body),
        DownstreamProtocol::AnthropicMessages => urp::decode::anthropic::decode_request_owned(body),
        DownstreamProtocol::Gemini => urp::decode::gemini::decode_request_owned(body),
    };
    decoded.map_err(|e| AppError::new(StatusCode::BAD_REQUEST, "invalid_request", e))
}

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
                .get_or_try_init(|| state.user_store.group_billing_ratios())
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

pub(in crate::handlers) fn resolve_max_multiplier(
    _req: &urp::UrpRequest,
    headers: &HeaderMap,
    auth: &crate::auth::AuthResult,
) -> Option<Multiplier> {
    resolve_max_multiplier_header(headers, auth)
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

pub(in crate::handlers) fn inject_monoize_context(
    auth: &crate::auth::AuthResult,
    req: &mut urp::UrpRequest,
) {
    req.context.username = auth.username.clone();
    req.context.api_key_id = auth.api_key_id.clone();
}

pub(in crate::handlers) fn strip_monoize_context(req: &mut urp::UrpRequest) {
    req.context.username = None;
    req.context.api_key_id = None;
}

pub(in crate::handlers) fn build_stream_decode_request(
    req: &urp::UrpRequest,
) -> urp::stream_decode::StreamDecodeRequest {
    urp::stream_decode::StreamDecodeRequest::new(
        req.model.clone(),
        req.extra_body
            .get("audio")
            .and_then(|v| v.get("format"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        messages_custom_bridge_names(req),
    )
}

pub(in crate::handlers) fn build_routing_stub(
    req: &urp::UrpRequest,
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
    req: &urp::UrpRequest,
    max_multiplier: Option<Multiplier>,
) -> RequestRoutingMeta {
    RequestRoutingMeta {
        requested_service_tier: usage::first_map_string(
            &req.extra_body,
            &["service_tier", "serviceTier", "speed"],
        )
        .map(str::to_owned),
        requested_inference_geo: usage::first_map_string(&req.extra_body, &["inference_geo"])
            .map(str::to_owned),
        model: req.model.clone(),
        max_multiplier,
        server_tool_usage_classes: server_tool_usage_classes_for_request(req),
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

/// Persistent reasoning has two wire contracts that never translate into each other or into
/// another protocol: the hosted Responses clock (`reasoning.experimental.persistent`) and the
/// Codex client-owned timeline, which marks the turn in `client_metadata` and sends a
/// `disabled` effort. An attempt that cannot carry the request's contract fails before
/// dispatch with a target-capability error, so routing tries the next Channel.
pub(in crate::handlers) fn reject_untranslatable_persistent(
    req: &urp::UrpRequest,
    attempt: &MonoizeAttempt,
) -> AppResult<()> {
    let codex = attempt.provider_type == ProviderType::Responses
        && attempt.responses.dialect == crate::monoize_routing::ResponsesDialect::Codex;
    let message = if codex
        && req
            .reasoning
            .as_ref()
            .is_some_and(|reasoning| reasoning.persistent().is_some())
    {
        "Persistent reasoning with the hosted clock requires a Standard Responses upstream. \
         The selected Codex channel cannot preserve the deadline."
    } else if !codex && codex_persistent_turn(&req.extra_body) {
        "A Codex persistent reasoning turn requires a Codex Responses upstream. \
         The selected channel cannot preserve the client-owned deadline."
    } else {
        return Ok(());
    };
    let mut error = AppError::new(
        StatusCode::BAD_REQUEST,
        "unsupported_persistent_reasoning",
        message,
    );
    error.target_capability = true;
    Err(error)
}

/// Codex marks a persistent turn with `reasoning_effort: "persistent"` in its turn metadata.
fn codex_persistent_turn(extra_body: &HashMap<String, Value>) -> bool {
    extra_body
        .get("client_metadata")
        .and_then(|metadata| metadata.get("x-codex-turn-metadata"))
        .and_then(Value::as_str)
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .is_some_and(|turn| {
            turn.get("reasoning_effort").and_then(Value::as_str) == Some("persistent")
        })
}

pub(in crate::handlers) fn build_embeddings_routing_stub(
    model: &str,
    max_multiplier: Option<Multiplier>,
    service_tier: Option<&Value>,
) -> RequestRoutingMeta {
    RequestRoutingMeta {
        requested_service_tier: service_tier.and_then(Value::as_str).map(str::to_owned),
        requested_inference_geo: None,
        model: model.to_string(),
        max_multiplier,
        server_tool_usage_classes: Vec::new(),
        affinity_explicit: None,
        affinity_prefix_hash: short_xxh3_hex(model),
        responses_ws_policy: ResponsesWsRoutePolicy::None,
    }
}

/// Captures response identity metadata from `ResponseStart` when collecting an
/// upstream URP stream into a single `UrpResponse`.
#[derive(Default)]
pub(in crate::handlers) struct CollectedStreamMeta {
    id: Option<String>,
    model: Option<String>,
    created_at: Option<i64>,
}

impl CollectedStreamMeta {
    pub(in crate::handlers) fn observe_start(
        &mut self,
        id: String,
        model: String,
        created_at: Option<i64>,
    ) {
        if !id.is_empty() {
            self.id = Some(id);
        }
        if !model.is_empty() {
            self.model = Some(model);
        }
        if created_at.is_some() {
            self.created_at = created_at;
        }
    }

    pub(in crate::handlers) fn build_response(
        &mut self,
        fallback_model: &str,
        outcome: Option<urp::ResponseOutcome>,
        finish_reason: Option<urp::FinishReason>,
        usage: Option<urp::Usage>,
        output: Vec<urp::TerminalNode>,
        extra_body: HashMap<String, Value>,
    ) -> urp::UrpResponse {
        let id = extra_body
            .get("id")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .or_else(|| self.id.take())
            .unwrap_or_else(|| "resp_stream_collected".to_string());
        let model = extra_body
            .get("model")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .or_else(|| self.model.take())
            .unwrap_or_else(|| fallback_model.to_string());
        let created_at = extra_body
            .get("created_at")
            .and_then(Value::as_i64)
            .or(self.created_at.take());
        urp::UrpResponse {
            outcome,
            id,
            model,
            created_at,
            output: urp::TerminalNode::into_nodes(output),
            finish_reason,
            usage,
            extra_body,
        }
    }
}

/// Attaches structured stream-failure evidence to a collected-stream error
/// without fabricating an `upstream_status` (preserving non-retry / non-blast
/// semantics while allowing passive health sampling via `upstream_code`).
pub(in crate::handlers) fn attach_collected_stream_failure_evidence(
    error: &mut AppError,
    upstream_response: upstream::FailureResponse,
) {
    error.actual_upstream_status = upstream_response.status();
    if error.upstream_code.is_none() && error.code.starts_with("upstream_") {
        error.upstream_code = Some(error.code.clone());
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

#[cfg(test)]
mod routing_media_context_tests {
    use super::*;

    fn assert_context(request: &urp::UrpRequest, audio_format: Option<&str>) {
        let before = serde_json::to_value(request).unwrap();
        let decode = build_stream_decode_request(request);
        let routing = build_routing_stub(request, Some("1.5".parse().unwrap()));
        assert_eq!(decode.model, request.model);
        assert_eq!(decode.audio_output_format.as_deref(), audio_format);
        assert_eq!(routing.model, request.model);
        assert_eq!(routing.max_multiplier.unwrap().to_string(), "1.5");
        assert_eq!(serde_json::to_value(request).unwrap(), before);
    }

    #[test]
    fn chat_audio_context_keeps_output_format_separate_from_responses_input() {
        for stream in [false, true] {
            let request = urp::decode::openai_chat::decode_request(&json!({
                "model":"chat-audio", "stream":stream, "audio":{"format":"pcm16", "voice":"alloy"},
                "messages":[{"role":"user", "content":[
                    {"type":"input_audio", "input_audio":{"data":"YQ==", "format":"wav"}}
                ]}]
            }))
            .unwrap();
            assert_context(&request, Some("pcm16"));
            let wire =
                urp::encode::openai_responses::encode_request_checked(&request, &request.model)
                    .unwrap();
            assert_eq!(
                wire["input"][0]["content"][0],
                json!({"type":"input_audio", "audio_url":"data:audio/wav;base64,YQ=="})
            );
        }
    }

    #[test]
    fn gemini_private_file_context_does_not_require_a_responses_media_carrier() {
        for stream in [false, true] {
            let mut request = urp::decode::gemini::decode_request(&json!({
                "model":"gemini-files", "contents":[{"role":"user", "parts":[
                    {"fileData":{"mimeType":"application/pdf", "fileUri":"https://generativelanguage.googleapis.com/v1beta/files/source-file"}}
                ]}]
            })).unwrap();
            request.stream = Some(stream);
            assert!(
                urp::encode::openai_responses::encode_request_checked(&request, &request.model)
                    .is_err()
            );
            assert_context(&request, None);
        }
    }
}
