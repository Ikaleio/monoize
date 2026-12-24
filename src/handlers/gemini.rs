use super::embeddings::{GEMINI_ACTIONS, GeminiEmbedding, create_gemini_embeddings};
use super::exchange::{Framing, count_tokens, stream_response, whole_response};
use super::*;
use crate::urp::codec::gemini;
use axum::extract::{OriginalUri, Query};
use axum::http::{Method, Uri};
use percent_encoding::percent_decode_str;

const V1_MODELS: &str = "/v1/models/";
const V1BETA_MODELS: &str = "/v1beta/models/";
const DECISIONS: &str = "/v1beta/decisions";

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
        Method::POST => model_tail(path).is_some() || is_decision_path(path),
        Method::GET | Method::HEAD => is_gemini_discovery_path(path),
        _ => false,
    }
}

fn is_gemini_discovery_path(path: &str) -> bool {
    let path = path.strip_prefix("/api").unwrap_or(path);
    path == "/v1beta/models" || path.starts_with(V1BETA_MODELS)
}

fn is_decision_path(path: &str) -> bool {
    path.strip_prefix("/api").unwrap_or(path) == DECISIONS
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
    if (model_tail(path).is_some() || is_gemini_discovery_path(path) || is_decision_path(path))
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

pub(super) async fn authenticate(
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
        .unwrap_or_else(|error| error_response(DownstreamProtocol::Gemini, error, None))
}

enum Action {
    Generate,
    Stream(Framing),
    CountTokens,
}

fn parse_action(uri: &Uri, action: &str) -> AppResult<Action> {
    match action {
        "generateContent" => Ok(Action::Generate),
        "countTokens" => Ok(Action::CountTokens),
        "streamGenerateContent" => {
            let Query(query) = Query::<Vec<(String, String)>>::try_from_uri(uri).map_err(|_| {
                AppError::new(StatusCode::BAD_REQUEST, "invalid_request", "invalid query")
            })?;
            let wants_sse = query
                .iter()
                .any(|(key, value)| key == "alt" && value == "sse");
            Ok(Action::Stream(match wants_sse {
                // GEM-9a: no heartbeat. `@google/genai` matches `^data: ` at the buffer start,
                // so a comment frame stalls it until it fails with "Incomplete JSON segment".
                true => Framing::Sse(b""),
                false => Framing::GeminiJsonArray,
            }))
        }
        _ => Err(unknown_action()),
    }
}

/// The request that `countTokens` is about, which stands in the body or is the body.
fn counted_request(mut body: Value) -> AppResult<Value> {
    for name in ["generateContentRequest", "generate_content_request"] {
        if let Some(request) = body.get_mut(name) {
            return Ok(request.take());
        }
    }
    if body["contents"].is_array() {
        return Ok(body);
    }
    Err(AppError::new(
        StatusCode::BAD_REQUEST,
        "invalid_request",
        "expected contents or generateContentRequest",
    ))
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
    let auth = authenticate(request.headers(), request.extensions(), &state).await?;
    let (tail, gemini_v1) = model_route(request.uri().path()).expect("Gemini model route");
    let (model, action) = tail.rsplit_once(':').ok_or_else(unknown_action)?;
    if let Some(action) = GEMINI_ACTIONS.into_iter().find(|known| *known == action) {
        let target = GeminiEmbedding {
            model: parse_model(model)?,
            action,
            is_v1: gemini_v1,
        };
        return create_gemini_embeddings(state, auth, request, target).await;
    }
    let action = parse_action(request.uri(), action)?;
    let model = parse_model(model)?;
    let headers = request.headers().clone();
    let crate::payload::JsonBody(mut body) =
        crate::payload::JsonBody::from_request(request, &state).await?;
    let request_id = Some(canonical_request_id(&headers));
    let client = DownstreamProtocol::Gemini;
    let mut caller = Caller::new(state, auth, client, headers, request_id);
    let is_stream = matches!(action, Action::Stream(_));
    if matches!(action, Action::CountTokens) {
        caller.identify(body.as_object());
        body = counted_request(body)?;
    } else {
        caller.receive(&body, is_stream).await;
    }
    let mut request = gemini::decode_request(body)?;
    request.model.clone_from(&model);
    request.stream = Some(is_stream);
    let mut incoming = Incoming {
        shown_model: Some(model),
        gemini_v1,
        gemini_array: matches!(action, Action::Stream(Framing::GeminiJsonArray)),
        ..Incoming::new(request)
    };
    caller.accept(&mut incoming).await?;
    match action {
        Action::Stream(framing) => stream_response(caller, incoming, framing).await,
        Action::Generate => {
            let (body, headers) = whole_response(caller, incoming).await?;
            Ok(gemini_nonstream_response(body, headers))
        }
        Action::CountTokens => {
            let (body, headers) = count_tokens(caller, incoming).await?;
            Ok(json_with_headers(body, headers))
        }
    }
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
        .unwrap_or_else(|error| error_response(DownstreamProtocol::Gemini, error, None))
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
    let mut model = json!({
        "name": format!("models/{id}"),
        "displayName": id,
        "supportedGenerationMethods": ["generateContent", "streamGenerateContent", "countTokens"],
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
