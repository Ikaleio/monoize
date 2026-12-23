use super::*;
use axum::extract::{OriginalUri, Query};
use axum::http::{Method, Uri};
use percent_encoding::percent_decode_str;

const V1_MODELS: &str = "/v1/models/";
const V1BETA_MODELS: &str = "/v1beta/models/";

fn model_route(path: &str) -> Option<(&str, bool)> {
    let path = path.strip_prefix("/api").unwrap_or(path);
    path.strip_prefix(V1_MODELS)
        .map(|tail| (tail, true))
        .or_else(|| path.strip_prefix(V1BETA_MODELS).map(|tail| (tail, false)))
}

pub(crate) fn model_tail(path: &str) -> Option<&str> {
    model_route(path).map(|(tail, _)| tail)
}

pub(crate) fn is_gemini_request(method: &Method, path: &str) -> bool {
    match *method {
        Method::POST => model_tail(path).is_some(),
        Method::GET | Method::HEAD => is_gemini_discovery_path(path),
        _ => false,
    }
}

fn is_gemini_discovery_path(path: &str) -> bool {
    let path = path.strip_prefix("/api").unwrap_or(path);
    path == "/v1beta/models" || path.starts_with(V1BETA_MODELS)
}

#[derive(Clone)]
pub(crate) struct QueryKey(pub(crate) String);

pub(crate) async fn remove_query_key(
    mut request: Request,
    next: axum::middleware::Next,
) -> Response {
    strip_query_key(&mut request);
    next.run(request).await
}

pub(crate) fn strip_query_key(request: &mut Request) {
    let path = request.uri().path();
    if (model_tail(path).is_some() || is_gemini_discovery_path(path))
        && let Some(uri) = without_query_key(request.uri())
    {
        if let Ok(Query(pairs)) = Query::<Vec<(String, String)>>::try_from_uri(request.uri())
            && let Some((_, key)) = pairs.into_iter().find(|(name, _)| name == "key")
        {
            request.extensions_mut().insert(QueryKey(key));
        }
        *request.uri_mut() = uri;
        if let Some(OriginalUri(original)) = request.extensions_mut().get_mut::<OriginalUri>()
            && let Some(uri) = without_query_key(original)
        {
            *original = uri;
        }
    }
}

fn without_query_key(uri: &Uri) -> Option<Uri> {
    let query = uri.query()?;
    let is_key = |pair: &str| {
        let name = pair.split_once('=').map_or(pair, |(name, _)| name);
        percent_decode_str(name).eq(b"key".iter().copied())
    };
    if !query.split('&').any(is_key) {
        return None;
    }
    let mut path = uri.path().to_owned();
    for (index, pair) in query.split('&').filter(|pair| !is_key(pair)).enumerate() {
        path.push(if index == 0 { '?' } else { '&' });
        path.push_str(pair);
    }
    let mut parts = uri.clone().into_parts();
    parts.path_and_query = Some(
        path.parse()
            .expect("removing query pairs preserves a valid URI"),
    );
    Some(Uri::from_parts(parts).expect("only the URI query changed"))
}

async fn authenticate(
    headers: &HeaderMap,
    extensions: &axum::http::Extensions,
    state: &AppState,
) -> AppResult<crate::auth::AuthResult> {
    let key = headers
        .get("x-goog-api-key")
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
        .or_else(|| extensions.get::<QueryKey>().map(|key| key.0.as_str()));
    auth_tenant_with_gemini_key(headers, state, key).await
}

pub(super) fn error_response(err: AppError) -> Response {
    let body = urp::encode::gemini::error_json(err.status, &err.message);
    let err = err.into_inner();
    let mut response = (err.status, Json(body)).into_response();
    crate::error::append_forwarded_headers(&mut response, err.forwarded_headers);
    response
}

/// DG1: the percent-decoded model id without one leading `models/`.
fn parse_model(raw: &str) -> AppResult<String> {
    let invalid = || {
        AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "invalid model path",
        )
    };
    let model = percent_decode_str(raw)
        .decode_utf8()
        .map_err(|_| invalid())?;
    let model = model.strip_prefix("models/").unwrap_or(&model);
    if model.is_empty() {
        return Err(invalid());
    }
    Ok(model.to_owned())
}

pub(crate) async fn post_model(State(state): State<AppState>, request: Request) -> Response {
    let state = state
        .with_client_wire(ProviderType::Gemini, request.uri(), request.headers())
        .for_request()
        .await;
    post_model_inner(state, request)
        .await
        .unwrap_or_else(error_response)
}

enum GeminiAction {
    Generate,
    Stream(StreamFraming),
    CountTokens,
    EmbedContent,
    BatchEmbedContents,
}

fn parse_gemini_action(uri: &axum::http::Uri, action: &str) -> AppResult<GeminiAction> {
    match action {
        "generateContent" => Ok(GeminiAction::Generate),
        "streamGenerateContent" => {
            let Query(query) = Query::<Vec<(String, String)>>::try_from_uri(uri).map_err(|_| {
                AppError::new(StatusCode::BAD_REQUEST, "invalid_request", "invalid query")
            })?;
            let framing = if query
                .iter()
                .any(|(key, value)| key == "alt" && value == "sse")
            {
                // GEM-9a: no heartbeat. `@google/genai` matches `^data: ` at the buffer start,
                // so a comment frame stalls it until it fails with "Incomplete JSON segment".
                StreamFraming::Sse(b"")
            } else {
                StreamFraming::GeminiJsonArray
            };
            Ok(GeminiAction::Stream(framing))
        }
        "countTokens" => Ok(GeminiAction::CountTokens),
        "embedContent" => Ok(GeminiAction::EmbedContent),
        "batchEmbedContents" => Ok(GeminiAction::BatchEmbedContents),
        _ => Err(unknown_action()),
    }
}

async fn forward_gemini_count_tokens(
    state: &AppState,
    headers: &HeaderMap,
    auth: &crate::auth::AuthResult,
    model: String,
    gemini_v1: bool,
    body: &Value,
) -> AppResult<Response> {
    let body = if let Some(request) = body
        .get("generateContentRequest")
        .or_else(|| body.get("generate_content_request"))
    {
        request
    } else if body.get("contents").is_some_and(Value::is_array) {
        body
    } else {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "expected contents or generateContentRequest",
        ));
    };
    let mut req = decode_urp_body(DownstreamProtocol::Gemini, body)?;
    req.model = model;
    req.context.gemini_v1 = gemini_v1;
    req.stream = Some(false);
    count_tokens::forward_count(state, headers, auth, DownstreamProtocol::Gemini, req).await
}

fn gemini_nonstream_response(
    value: Value,
    forwarded_headers: crate::error::ForwardedHeaders,
) -> Response {
    // DG2a: only the encoded error envelope overrides the served response's HTTP 200.
    let status = value
        .pointer("/error/code")
        .and_then(Value::as_u64)
        .and_then(|code| u16::try_from(code).ok())
        .and_then(|code| StatusCode::from_u16(code).ok());
    let mut response = crate::payload::json_response(value);
    if let Some(status) = status {
        *response.status_mut() = status;
    }
    crate::error::append_forwarded_headers(&mut response, forwarded_headers);
    response
}

async fn post_model_inner(state: AppState, request: Request) -> AppResult<Response> {
    let mut auth = authenticate(request.headers(), request.extensions(), &state).await?;
    let (tail, gemini_v1) = model_route(request.uri().path()).expect("Gemini model route");
    let (model, action) = tail.rsplit_once(':').ok_or_else(unknown_action)?;
    let action = parse_gemini_action(request.uri(), action)?;
    let model = parse_model(model)?;
    let headers = request.headers().clone();
    let crate::payload::JsonBody(body) =
        crate::payload::JsonBody::from_request(request, &state).await?;
    let received_at = Instant::now();
    auth.client_session_ids = crate::client_sessions::collect(&headers, body.as_object());
    let mode = match action {
        GeminiAction::CountTokens => {
            return forward_gemini_count_tokens(&state, &headers, &auth, model, gemini_v1, &body)
                .await;
        }
        GeminiAction::EmbedContent => {
            return embeddings::forward_gemini_embeddings(
                &state, &headers, &auth, model, false, &body,
            )
            .await;
        }
        GeminiAction::BatchEmbedContents => {
            return embeddings::forward_gemini_embeddings(
                &state, &headers, &auth, model, true, &body,
            )
            .await;
        }
        GeminiAction::Generate => None,
        GeminiAction::Stream(framing) => Some(framing),
    };
    let downstream = DownstreamProtocol::Gemini;
    let request_id = Some(canonical_request_id(&headers));
    let session = state
        .request_capture
        .maybe_start_session(
            &state.monoize_runtime,
            &auth,
            request_id.clone(),
            downstream.into(),
            mode.is_some(),
        )
        .await;
    let raw_input = Arc::new(if session.is_some() {
        body.clone()
    } else {
        Value::Null
    });
    let mut req = decode_urp_body_owned(downstream, body)?;
    req.model.clone_from(&model);
    req.context.downstream_model = Some(model);
    req.context.gemini_v1 = gemini_v1;
    req.stream = Some(mode.is_some());
    apply_configured_model_redirects_to_model(&state, &mut req.model, &auth);
    ensure_model_allowed(&auth, &req.model)?;
    resolve_model_suffix(&state, &mut req).await?;
    normalize_client_request(&state, &auth, &mut req);
    let max_multiplier = resolve_max_multiplier(&req, &headers, &auth);
    let request_ip = extract_client_ip(&headers);
    let capture = RequestCaptureContext { raw_input, session };
    if let Some(framing) = mode {
        if matches!(framing, StreamFraming::GeminiJsonArray) {
            req.extra_body
                .insert(urp::GEMINI_ARRAY_STREAM_KEY.into(), Value::Bool(true));
        }
        return commit_forward_event_stream(
            downstream,
            request_id.clone(),
            framing,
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
                        ws_turn: None,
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
    let task_state = Arc::new(AdmittedRequestTaskState::new(received_at));
    let watch = DownstreamGone(task_state.clone());
    let handle = crate::payload::spawn(Box::pin(async move {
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
    }));
    let (value, forwarded_headers) = join_while_client_present(handle, watch).await?;
    Ok(gemini_nonstream_response(value, forwarded_headers))
}

fn unknown_action() -> AppError {
    AppError::new(
        StatusCode::NOT_FOUND,
        "not_found",
        "unknown Gemini model action",
    )
}

pub(crate) async fn get_models(State(state): State<AppState>, request: Request) -> Response {
    let state = state.for_request().await;
    get_models_inner(&state, request)
        .await
        .unwrap_or_else(error_response)
}

async fn get_models_inner(state: &AppState, request: Request) -> AppResult<Response> {
    let auth = authenticate(request.headers(), request.extensions(), state).await?;
    if model_tail(request.uri().path()).is_none()
        && let Some(key) = auth.passthrough_api_key.as_deref()
        && let Some(source) = state
            .lite
            .as_ref()
            .and_then(|lite| lite.model_list_upstream())
        && source.is_gemini()
    {
        return source.fetch(key, request.headers(), request.uri()).await;
    }
    let models = visible_models(state, request.headers(), auth).await?;
    let detail = model_tail(request.uri().path())
        .map(|tail| visible_model(&models, &parse_model(tail)?))
        .transpose()?;
    let selected = detail.map(std::slice::from_ref).unwrap_or(&models);
    let metadata = state
        .model_registry_store
        .model_token_limits(selected.iter().map(|m| m.target.as_ref()))
        .await
        .map_err(|err| {
            AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "model_store_error", err)
        })?;
    let descriptor = |m: &VisibleModel| model_descriptor(&m.id, metadata.get(m.target.as_ref()));
    if let Some(model) = detail {
        return Ok(Json(descriptor(model)).into_response());
    }
    #[derive(serde::Serialize)]
    struct List {
        models: Vec<Value>,
    }
    Ok(Json(List {
        models: selected.iter().map(descriptor).collect(),
    })
    .into_response())
}

fn model_descriptor(
    id: &str,
    metadata: Option<&crate::model_registry_store::ModelTokenLimits>,
) -> Value {
    let methods = if id.to_ascii_lowercase().contains("embed") {
        json!(["embedContent", "batchEmbedContents"])
    } else {
        json!(["generateContent", "streamGenerateContent", "countTokens"])
    };
    let mut model = json!({
        "name": format!("models/{id}"),
        "displayName": id,
        "supportedGenerationMethods": methods,
    });
    if let Some(metadata) = metadata {
        if let Some(limit) = metadata.max_input_tokens {
            model["inputTokenLimit"] = json!(limit);
        }
        if let Some(limit) = metadata.max_output_tokens {
            model["outputTokenLimit"] = json!(limit);
        }
    }
    model
}
