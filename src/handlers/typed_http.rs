use super::*;

#[path = "wire_bookmark.rs"]
mod wire_bookmark;

enum ResponsesDecodePrefix {
    Http(wire_bookmark::Prefix),
    Ws(crate::handlers::responses_websocket::WsUrpPrefix),
}

pub(crate) async fn create_response(
    State(state): State<AppState>,
    request: Request,
) -> AppResult<Response> {
    let state = state
        .with_client_wire(ProviderType::Responses, request.uri(), request.headers())
        .for_request()
        .await;
    let headers = request.headers().clone();
    let auth = auth_tenant(&headers, &state).await?;
    let (body, prefix) = wire_bookmark::read(request, &state, &auth).await?;
    create_responses_inner(
        state,
        headers,
        auth,
        body,
        None,
        prefix.map(ResponsesDecodePrefix::Http),
    )
    .await
}

pub(crate) async fn create_response_prefer_websocket(
    state: AppState,
    headers: HeaderMap,
    body: Value,
    turn: crate::upstream_websocket::ResponsesWsTurn,
    ws_prefix: Option<crate::handlers::responses_websocket::WsUrpPrefix>,
) -> AppResult<Response> {
    let state = state.for_request().await;
    let auth = auth_tenant(&headers, &state).await?;
    create_responses_inner(
        state,
        headers,
        auth,
        body,
        Some(turn),
        ws_prefix.map(ResponsesDecodePrefix::Ws),
    )
    .await
}

struct TypedHttpDispatch {
    state: AppState,
    auth: crate::auth::AuthResult,
    headers: HeaderMap,
    req: urp::UrpRequest,
    downstream: DownstreamProtocol,
    request_id: Option<String>,
    max_multiplier: Option<Multiplier>,
    request_ip: Option<String>,
    capture: RequestCaptureContext,
    ws_turn: Option<crate::upstream_websocket::ResponsesWsTurn>,
    keep_alive: &'static [u8],
    received_at: std::time::Instant,
}

async fn dispatch_typed_http(dispatch: TypedHttpDispatch) -> AppResult<Response> {
    let TypedHttpDispatch {
        state,
        auth,
        headers,
        req,
        downstream,
        request_id,
        max_multiplier,
        request_ip,
        capture,
        ws_turn,
        keep_alive,
        received_at,
    } = dispatch;
    if req.stream.unwrap_or(false) {
        return commit_forward_event_stream(
            downstream,
            request_id.clone(),
            StreamFraming::Sse(keep_alive),
            move |commit, tx| {
                forward_stream_typed(
                    StreamForwardRequest {
                        state,
                        auth,
                        max_multiplier,
                        downstream,
                        request_id,
                        request_ip,
                        capture,
                        ws_turn,
                        commit,
                        received_at,
                    },
                    req,
                    headers,
                    tx,
                )
            },
        )
        .await;
    }

    let session_id = extract_client_session_id(&headers);
    let task_state = std::sync::Arc::new(AdmittedRequestTaskState::new(received_at));
    let watch = DownstreamGone(task_state.clone());
    let handle = crate::payload::spawn({
        let task_state = task_state.clone();
        Box::pin(async move {
            forward_nonstream_typed_with_task_state(
                NonstreamRequest {
                    state: &state,
                    auth: &auth,
                    max_multiplier,
                    downstream,
                    request_id,
                    request_ip,
                    capture,
                    task_state: Some(&task_state),
                    headers: Some(headers),
                },
                req,
                session_id,
            )
            .await
        })
    });
    let (value, forwarded_headers) = join_while_client_present(handle, watch).await?;
    let mut response = crate::payload::json_response(value);
    crate::error::append_forwarded_headers(&mut response, forwarded_headers);
    Ok(response)
}

async fn create_responses_inner(
    state: AppState,
    headers: HeaderMap,
    mut auth: crate::auth::AuthResult,
    body: Value,
    ws_turn: Option<crate::upstream_websocket::ResponsesWsTurn>,
    prefix: Option<ResponsesDecodePrefix>,
) -> AppResult<Response> {
    let received_at = std::time::Instant::now();
    auth.client_session_ids = crate::client_sessions::collect(&headers, body.as_object());
    let request_id = extract_request_id(&headers);
    // Session starts before decode so the body is deep-cloned only when a
    // capture session exists. The top-level "stream" bool is exactly what the
    // decoder assigns to `req.stream` for this protocol.
    let capture_session = state
        .request_capture
        .maybe_start_session(
            &state.monoize_runtime,
            &auth,
            request_id.clone(),
            DownstreamProtocol::Responses.into(),
            body.get("stream").and_then(Value::as_bool).unwrap_or(false),
        )
        .await;
    let raw_input = Arc::new(if capture_session.is_some() {
        match prefix.as_ref() {
            Some(ResponsesDecodePrefix::Http(p)) => p.full_input().unwrap_or_else(|| body.clone()),
            Some(ResponsesDecodePrefix::Ws(p)) => p.full_input(&body).await?,
            None => body.clone(),
        }
    } else {
        Value::Null
    });
    if !body.is_object() {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "body must be object",
        ));
    }
    let mut req = match prefix {
        Some(ResponsesDecodePrefix::Http(p)) => p.decode(body)?,
        Some(ResponsesDecodePrefix::Ws(p)) => p.decode(body).await?,
        None => decode_urp_body_owned(DownstreamProtocol::Responses, body)?,
    };
    apply_configured_model_redirects_to_model(&state, &mut req.model, &auth);
    ensure_model_allowed(&auth, &req.model)?;
    apply_ingress_media(&state, &auth, &mut req).await?;
    let max_multiplier = resolve_max_multiplier(&req, &headers, &auth);
    let request_ip = extract_client_ip(&headers);
    let capture = RequestCaptureContext {
        raw_input,
        session: capture_session,
    };
    if req
        .extra_body
        .get("background")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "background_not_supported",
            "background not supported",
        ));
    }

    responses_history::prepare(&state, &auth, &mut req, ws_turn.as_ref(), &headers).await?;

    dispatch_typed_http(TypedHttpDispatch {
        state,
        auth,
        headers,
        req,
        downstream: DownstreamProtocol::Responses,
        request_id,
        max_multiplier,
        request_ip,
        capture,
        ws_turn,
        keep_alive: api_stream_keep_alive(),
        received_at,
    })
    .await
}

pub(crate) async fn create_chat_completions(
    State(state): State<AppState>,
    request: Request,
) -> AppResult<Response> {
    let state = state
        .with_client_wire(
            ProviderType::ChatCompletion,
            request.uri(),
            request.headers(),
        )
        .for_request()
        .await;
    let headers = request.headers().clone();
    let mut auth = auth_tenant(&headers, &state).await?;
    let crate::payload::JsonBody(body) =
        crate::payload::JsonBody::from_request(request, &state).await?;
    let received_at = std::time::Instant::now();
    auth.client_session_ids = crate::client_sessions::collect(&headers, body.as_object());
    let request_id = extract_request_id(&headers);
    let capture_session = state
        .request_capture
        .maybe_start_session(
            &state.monoize_runtime,
            &auth,
            request_id.clone(),
            DownstreamProtocol::ChatCompletions.into(),
            body.get("stream").and_then(Value::as_bool).unwrap_or(false),
        )
        .await;
    let raw_input = Arc::new(if capture_session.is_some() {
        body.clone()
    } else {
        Value::Null
    });
    if !body.is_object() {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "body must be object",
        ));
    }
    let mut req = decode_urp_body_owned(DownstreamProtocol::ChatCompletions, body)?;
    apply_configured_model_redirects_to_model(&state, &mut req.model, &auth);
    ensure_model_allowed(&auth, &req.model)?;
    apply_ingress_media(&state, &auth, &mut req).await?;
    let max_multiplier = resolve_max_multiplier(&req, &headers, &auth);
    let request_ip = extract_client_ip(&headers);
    let capture = RequestCaptureContext {
        raw_input,
        session: capture_session,
    };
    dispatch_typed_http(TypedHttpDispatch {
        state,
        auth,
        headers,
        req,
        downstream: DownstreamProtocol::ChatCompletions,
        request_id,
        max_multiplier,
        request_ip,
        capture,
        ws_turn: None,
        keep_alive: api_stream_keep_alive(),
        received_at,
    })
    .await
}

pub(crate) async fn create_messages(State(state): State<AppState>, request: Request) -> Response {
    let state = state
        .with_client_wire(ProviderType::Messages, request.uri(), request.headers())
        .for_request()
        .await;
    let headers = request.headers().clone();
    let request_id = canonical_request_id(&headers);
    let wire_request_id = messages_wire_request_id(&request_id);
    let result = async {
        let auth = auth_tenant(&headers, &state).await?;
        let crate::payload::JsonBody(body) =
            crate::payload::JsonBody::from_request(request, &state).await?;
        create_messages_inner(state, headers, auth, body, request_id).await
    }
    .await;
    let mut response =
        result.unwrap_or_else(|error| anthropic_error_response(error, Some(&wire_request_id)));
    insert_messages_request_id_header(&mut response, &wire_request_id);
    response
}

async fn create_messages_inner(
    state: AppState,
    headers: HeaderMap,
    mut auth: crate::auth::AuthResult,
    body: Value,
    request_id: String,
) -> AppResult<Response> {
    let received_at = std::time::Instant::now();
    auth.client_session_ids = crate::client_sessions::collect(&headers, body.as_object());
    let request_id = Some(request_id);
    let capture_session = state
        .request_capture
        .maybe_start_session(
            &state.monoize_runtime,
            &auth,
            request_id.clone(),
            DownstreamProtocol::AnthropicMessages.into(),
            body.get("stream").and_then(Value::as_bool).unwrap_or(false),
        )
        .await;
    let raw_input = Arc::new(if capture_session.is_some() {
        body.clone()
    } else {
        Value::Null
    });
    if !body.is_object() {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "body must be object",
        ));
    }
    let mut req = decode_urp_body_owned(DownstreamProtocol::AnthropicMessages, body)?;
    req.context.anthropic_client_headers = anthropic_client_headers(&headers);
    apply_configured_model_redirects_to_model(&state, &mut req.model, &auth);
    ensure_model_allowed(&auth, &req.model)?;
    apply_ingress_media(&state, &auth, &mut req).await?;
    let max_multiplier = resolve_max_multiplier(&req, &headers, &auth);
    let request_ip = extract_client_ip(&headers);
    let capture = RequestCaptureContext {
        raw_input,
        session: capture_session,
    };
    dispatch_typed_http(TypedHttpDispatch {
        state,
        auth,
        headers,
        req,
        downstream: DownstreamProtocol::AnthropicMessages,
        request_id,
        max_multiplier,
        request_ip,
        capture,
        ws_turn: None,
        keep_alive: messages_stream_keep_alive(),
        received_at,
    })
    .await
}
