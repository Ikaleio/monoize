use super::*;

pub(in crate::handlers) fn decode_urp_request(
    protocol: DownstreamProtocol,
    known: Value,
    extra: Map<String, Value>,
) -> AppResult<urp::UrpRequest> {
    let merged = merge_known_and_extra(known, extra);
    decode_urp_body(protocol, &merged)
}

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

pub(in crate::handlers) fn merge_known_and_extra(known: Value, extra: Map<String, Value>) -> Value {
    let mut obj = known.as_object().cloned().unwrap_or_default();
    for (k, v) in extra {
        obj.insert(k, v);
    }
    Value::Object(obj)
}

pub(in crate::handlers) fn resolve_max_multiplier(
    req: &urp::UrpRequest,
    headers: &HeaderMap,
    auth: &crate::auth::AuthResult,
) -> Option<Multiplier> {
    let requested =
        read_max_multiplier_from_extra(req).or_else(|| parse_max_multiplier_header(headers));
    effective_max_multiplier(auth.max_multiplier, requested)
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

pub(in crate::handlers) fn read_max_multiplier_from_extra(
    req: &urp::UrpRequest,
) -> Option<Multiplier> {
    req.extra_body
        .get("max_multiplier")
        .and_then(Value::as_str)
        .and_then(parse_positive_multiplier)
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

pub(crate) fn typed_request_to_legacy(
    req: &urp::UrpRequest,
    max_multiplier: Option<Multiplier>,
) -> UrpRequest {
    let mut legacy = request_metadata(req, max_multiplier);
    legacy.messages_custom_tool_names = messages_custom_bridge_names(req);
    legacy
}

pub(in crate::handlers) fn build_routing_stub(
    req: &urp::UrpRequest,
    max_multiplier: Option<Multiplier>,
) -> UrpRequest {
    let mut routing = request_metadata(req, max_multiplier);
    routing.affinity_explicit = stable_affinity_field(req);
    if routing.affinity_explicit.is_none() {
        routing.affinity_prefix_hash = affinity_prefix_hash(req);
    }
    routing
}

fn request_metadata(req: &urp::UrpRequest, max_multiplier: Option<Multiplier>) -> UrpRequest {
    UrpRequest {
        requested_service_tier: usage::first_map_string(
            &req.extra_body,
            &["service_tier", "serviceTier", "speed"],
        )
        .map(str::to_owned),
        requested_inference_geo: usage::first_map_string(&req.extra_body, &["inference_geo"])
            .map(str::to_owned),
        audio_output_format: req
            .extra_body
            .get("audio")
            .and_then(|v| v.get("format"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        model: req.model.clone(),
        max_multiplier,
        server_tool_usage_classes: server_tool_usage_classes(req.tools.as_deref()),
        messages_custom_tool_names: HashSet::new(),
        affinity_explicit: None,
        affinity_prefix_hash: String::new(),
    }
}

pub(in crate::handlers) fn build_embeddings_routing_stub(
    model: &str,
    max_multiplier: Option<Multiplier>,
    service_tier: Option<&Value>,
) -> UrpRequest {
    UrpRequest {
        requested_service_tier: service_tier.and_then(Value::as_str).map(str::to_owned),
        requested_inference_geo: None,
        audio_output_format: None,
        model: model.to_string(),
        max_multiplier,
        server_tool_usage_classes: Vec::new(),
        messages_custom_tool_names: HashSet::new(),
        affinity_explicit: None,
        affinity_prefix_hash: short_xxh3_hex(model),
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

pub(in crate::handlers) fn read_max_multiplier_from_embeddings_body(
    body: &Value,
) -> Option<Multiplier> {
    body.as_object()
        .and_then(|obj| obj.get("max_multiplier"))
        .and_then(Value::as_str)
        .and_then(parse_positive_multiplier)
}

pub(in crate::handlers) fn resolve_max_multiplier_for_embeddings(
    body: &Value,
    headers: &HeaderMap,
    auth: &crate::auth::AuthResult,
) -> Option<Multiplier> {
    let requested = read_max_multiplier_from_embeddings_body(body)
        .or_else(|| parse_max_multiplier_header(headers));
    effective_max_multiplier(auth.max_multiplier, requested)
}

#[cfg(test)]
mod routing_media_context_tests {
    use super::*;

    fn assert_context(request: &urp::UrpRequest, audio_format: Option<&str>) {
        let before = serde_json::to_value(request).unwrap();
        let context = typed_request_to_legacy(request, Some("1.5".parse().unwrap()));
        assert_eq!(context.model, request.model);
        assert_eq!(context.audio_output_format.as_deref(), audio_format);
        assert_eq!(context.max_multiplier.unwrap().to_string(), "1.5");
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
