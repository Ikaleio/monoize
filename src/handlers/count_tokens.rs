use super::*;

pub async fn count_messages_tokens(State(state): State<AppState>, request: Request) -> Response {
    let state = state
        .with_client_wire(ProviderType::Messages, request.uri(), request.headers())
        .for_request()
        .await;
    let headers = request.headers().clone();
    let request_id = messages_wire_request_id(&canonical_request_id(&headers));
    let result = async {
        let auth = auth_tenant(&headers, &state).await?;
        let crate::payload::JsonBody(body) =
            crate::payload::JsonBody::from_request(request, &state).await?;
        let downstream = DownstreamProtocol::AnthropicMessages;
        let mut req = decode_urp_body(downstream, &body)?;
        drop(body);
        if req.model.trim().is_empty() {
            return Err(AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "missing model",
            ));
        }
        req.stream = Some(false);
        req.context.anthropic_client_headers = anthropic_client_headers(&headers);
        forward_count(&state, &headers, &auth, downstream, req).await
    }
    .await;
    let mut response =
        result.unwrap_or_else(|err| anthropic_error_response(err, Some(&request_id)));
    insert_messages_request_id_header(&mut response, &request_id);
    response
}

pub(super) async fn forward_count(
    state: &AppState,
    headers: &HeaderMap,
    auth: &crate::auth::AuthResult,
    downstream: DownstreamProtocol,
    mut req: urp::UrpRequest,
) -> AppResult<Response> {
    apply_configured_model_redirects_to_model(state, &mut req.model, auth);
    ensure_model_allowed(auth, &req.model)?;
    let max_multiplier = resolve_max_multiplier(&req, headers, auth);
    resolve_model_suffix(state, &mut req).await?;
    normalize_client_request(state, auth, &mut req);
    let routing = build_routing_stub(&req, max_multiplier);
    let mut attempts = build_count_attempts(state, &routing, auth).await?;
    attach_client_session_id(
        &mut attempts,
        extract_client_session_id(headers),
        Some(&req),
    );
    bind_media_request_routes(&mut req, &mut attempts)?;
    let mut driver = AttemptDriver::ignoring_channel_health(attempts);
    let mut original = PristineRequest::new(req);
    while let Some(mut slot) = driver.next(state).await {
        let req = original.take_for_slot(slot.position.final_slot).await?;
        match count_attempt(state, auth, downstream, req, &mut slot.attempt).await {
            Ok(response) => return Ok(response),
            Err(error) => {
                let failure = error.classify(state).await;
                driver
                    .count_failure(state, slot, &failure.error, failure.class)
                    .await;
            }
        }
    }
    if driver.last_failed_attempt.is_none() {
        return Err(AppError::new(
            StatusCode::NOT_FOUND,
            "not_found",
            format!(
                "token counting is not available for model {}",
                routing.model
            ),
        ));
    }
    Err(driver.exhausted_error(&routing.model, downstream))
}

async fn count_attempt(
    state: &AppState,
    auth: &crate::auth::AuthResult,
    downstream: DownstreamProtocol,
    mut req: urp::UrpRequest,
    attempt: &mut MonoizeAttempt,
) -> Result<Response, JsonCallError> {
    shape_request_for_attempt(&mut req, attempt, auth, downstream)?;
    apply_provider_request_media(state, attempt, &attempt.logical_model, &mut req).await?;
    attempt.normalize_request_capabilities(&mut req)?;
    let mut body = encode_request_for_provider(&mut req, attempt, downstream)?;
    let gemini = attempt.provider_type == ProviderType::Gemini;
    let count_request = body
        .as_object_mut()
        .expect("request encoders emit an object");
    let path = if gemini {
        count_request.retain(|key, _| {
            matches!(
                key.as_str(),
                "contents"
                    | "tools"
                    | "toolConfig"
                    | "safetySettings"
                    | "systemInstruction"
                    | "generationConfig"
                    | "cachedContent"
                    | "serviceTier"
                    | "continuationToken"
                    | "labels"
                    | "store"
            )
        });
        let model = gemini_upstream_model(&attempt.upstream_model);
        count_request.insert("model".to_owned(), Value::String(format!("models/{model}")));
        body = Value::Object(Map::from_iter([(
            "generateContentRequest".to_owned(),
            body,
        )]));
        gemini_model_path(model, "countTokens")
    } else {
        count_request.retain(|key, _| {
            matches!(
                key.as_str(),
                "model"
                    | "messages"
                    | "system"
                    | "tools"
                    | "tool_choice"
                    | "thinking"
                    | "output_config"
                    | "cache_control"
                    | "speed"
                    | "context_management"
                    | "mcp_servers"
            )
        });
        "/v1/messages/count_tokens".to_owned()
    };
    drop(req);
    let (mut value, mut headers, _) =
        call_json_attempt(state, attempt, &path, &mut body, false).await?;
    if !downstream.is_same_family(attempt.provider_type) {
        headers.clear();
    }
    let field = if gemini {
        "totalTokens"
    } else {
        "input_tokens"
    };
    let Some(count) = value.get(field).and_then(Value::as_u64) else {
        let mut error = AppError::new(
            StatusCode::BAD_GATEWAY,
            "invalid_upstream_response",
            "upstream response has no valid token count",
        );
        error.forwarded_headers = headers;
        return Err(error.into());
    };
    let body = if matches!(downstream, DownstreamProtocol::Gemini) {
        let mut body = json!({"totalTokens": count});
        if gemini {
            let members = value
                .as_object_mut()
                .expect("count response is a JSON object");
            for key in [
                "cachedContentTokenCount",
                "promptTokensDetails",
                "cacheTokensDetails",
            ] {
                if let Some(value) = members.remove(key) {
                    body[key] = value;
                }
            }
        }
        body
    } else {
        json!({"input_tokens": count})
    };
    Ok(json_with_headers(body, headers))
}
