mod account_balance;
mod anthropic_models;
mod attempts;
mod billing;
pub(crate) mod channel_probe;
mod compact;
mod count_tokens;
mod decisions;
pub(crate) mod gemini;
pub(crate) mod helpers;
pub(crate) mod image_api;
mod json_forward;
mod nonstream;
mod request_logging;
pub(crate) mod responses_history;
mod responses_websocket;
pub(crate) mod routing;
mod streaming;
pub(crate) mod usage;

use crate::app::AppState;
use crate::config::{ProviderAuthConfig, ProviderAuthType, ProviderConfig, ProviderType};
use crate::error::{AppError, AppResult};
use crate::exact_decimal::Multiplier;
use crate::monoize_routing::{VisibleModel, redirect_target};
use crate::payload::sse::WireEvent as Event;
use crate::request_capture::RequestCaptureSession;
use crate::transforms::{self, Phase, TransformRuleConfig};
use crate::upstream::{self, UpstreamCallError, UpstreamErrorKind};
use crate::urp;
use crate::users::BillingErrorKind;
use crate::users::{
    InsertRequestLog, REQUEST_LOG_STATUS_CLIENT_GONE, REQUEST_LOG_STATUS_ERROR,
    REQUEST_LOG_STATUS_SUCCESS,
};
use axum::Json;
use axum::extract::{FromRequest, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, mpsc};

use crate::settings::RetryableFailureClass;
use attempts::*;
use billing::*;
use helpers::*;
use json_forward::*;
use nonstream::*;
pub(crate) use request_logging::apply_usage_fields;
use request_logging::*;
use routing::*;
use streaming::*;
use usage::*;

pub use account_balance::{codex_usage, deepseek_user_balance};
pub(crate) use compact::classify_openai_compact_scheme;
pub use compact::compact_response;
pub use count_tokens::count_messages_tokens;
pub use decisions::{create_decisions, create_system_one};
pub use responses_websocket::responses_websocket;

fn ensure_model_allowed(auth: &crate::auth::AuthResult, logical_model: &str) -> AppResult<()> {
    if !auth.model_limits_enabled || auth.model_limits.is_empty() {
        return Ok(());
    }
    if auth.model_limits.iter().any(|model| model == logical_model) {
        return Ok(());
    }
    Err(AppError::new(
        StatusCode::FORBIDDEN,
        "model_not_allowed",
        format!("model '{logical_model}' is not allowed for this API key"),
    ))
}

/// The first matching API-key rule wins; global rules apply only when no
/// API-key rule matched.
async fn apply_configured_model_redirects_to_model(
    state: &AppState,
    model: &mut String,
    auth: &crate::auth::AuthResult,
) {
    if let Some(target) = redirect_target(model, &auth.model_redirects) {
        target.clone_into(model);
        return;
    }
    let runtime = state.monoize_runtime.read().await;
    if let Some(target) = redirect_target(model, &runtime.compiled_global_model_redirects) {
        target.clone_into(model);
    }
}

pub async fn metrics(State(state): State<AppState>) -> impl IntoResponse {
    state.metrics.render()
}

fn api_stream_keep_alive() -> &'static [u8] {
    crate::payload::sse::HEARTBEAT
}

struct DownstreamGone(std::sync::Arc<AdmittedRequestTaskState>);

impl Drop for DownstreamGone {
    fn drop(&mut self) {
        self.0.mark_client_gone();
    }
}

async fn join_while_client_present<T: Send + 'static>(
    handle: tokio::task::JoinHandle<T>,
    watch: DownstreamGone,
) -> T {
    match handle.await {
        Ok(value) => {
            std::mem::forget(watch);
            value
        }
        Err(err) if err.is_panic() => {
            std::mem::forget(watch);
            std::panic::resume_unwind(err.into_panic())
        }
        Err(_) => {
            std::mem::forget(watch);
            panic!("request worker was cancelled")
        }
    }
}

fn messages_stream_keep_alive() -> &'static [u8] {
    crate::payload::sse::PING
}

const CODEX_BASE_INSTRUCTIONS: &str = "You are Codex, a coding agent. Follow the user's instructions and repository guidance. Inspect the workspace before editing, preserve unrelated changes, make scoped changes, and verify completed work with the tools provided by the client.";

fn codex_model_descriptor(model_id: &str, priority: usize) -> Value {
    // These conservative values match Codex's unknown-model fallback rather than claiming
    // provider-specific capabilities that Monoize cannot prove from a logical model ID.
    json!({
        "slug": model_id,
        "display_name": model_id,
        "description": "Routed by Monoize.",
        "default_reasoning_level": null,
        "supported_reasoning_levels": [],
        "shell_type": "default",
        "visibility": "list",
        "supported_in_api": true,
        "priority": priority,
        "additional_speed_tiers": [],
        "service_tiers": [],
        "default_service_tier": null,
        "availability_nux": null,
        "upgrade": null,
        "base_instructions": CODEX_BASE_INSTRUCTIONS,
        "model_messages": null,
        "include_skills_usage_instructions": false,
        "supports_reasoning_summary_parameter": true,
        "default_reasoning_summary": "auto",
        "support_verbosity": false,
        "default_verbosity": null,
        "apply_patch_tool_type": null,
        "web_search_tool_type": "text",
        "truncation_policy": {
            "mode": "bytes",
            "limit": 10_000
        },
        "supports_parallel_tool_calls": false,
        "supports_image_detail_original": false,
        "context_window": 272_000,
        "max_context_window": 272_000,
        "auto_compact_token_limit": null,
        "comp_hash": null,
        "effective_context_window_percent": 95,
        "experimental_supported_tools": [],
        "input_modalities": ["text", "image"],
        "supports_search_tool": false,
        "use_responses_lite": false,
        "auto_review_model_override": null,
        "tool_mode": null,
        "multi_agent_version": null
    })
}

/// Lists visible models or returns the requested model in the client's protocol.
pub async fn list_models(
    State(state): State<AppState>,
    headers: HeaderMap,
    uri: axum::http::Uri,
    model: Option<axum::extract::Path<String>>,
) -> AppResult<Response> {
    // Both protocols accept x-api-key, so only protocol headers select Anthropic.
    let anthropic =
        headers.contains_key("anthropic-version") || headers.contains_key("anthropic-beta");
    let result = discover_models(&state, &headers, &uri, model.map(|path| path.0), anthropic).await;
    if !anthropic {
        return result;
    }
    let request_id = messages_wire_request_id(&canonical_request_id(&headers));
    let mut response =
        result.unwrap_or_else(|err| anthropic_error_response(err, Some(&request_id)));
    insert_messages_request_id_header(&mut response, &request_id);
    Ok(response)
}

async fn discover_models(
    state: &AppState,
    headers: &HeaderMap,
    uri: &axum::http::Uri,
    model: Option<String>,
    anthropic: bool,
) -> AppResult<Response> {
    let auth = auth_tenant(headers, state).await?;
    let models = visible_models(state, headers, auth).await?;
    let detail = model
        .as_deref()
        .map(|id| visible_model(&models, id))
        .transpose()?;
    if anthropic {
        return anthropic_models::discover(state, uri, &models, detail).await;
    }
    #[derive(serde::Serialize)]
    struct Model<'a> {
        id: &'a str,
        object: &'static str,
        created: u64,
        owned_by: &'static str,
    }
    #[derive(serde::Serialize)]
    struct List<'a> {
        object: &'static str,
        data: Vec<Model<'a>>,
        models: Vec<Value>,
    }
    fn descriptor(model: &VisibleModel) -> Model<'_> {
        Model {
            id: &model.id,
            object: "model",
            created: 0,
            owned_by: "monoize",
        }
    }
    if let Some(detail) = detail {
        return Ok(Json(descriptor(detail)).into_response());
    }

    let codex_models: Vec<Value> = state
        .monoize_runtime
        .read()
        .await
        .codex_model_ids
        .iter()
        .filter(|id| models.binary_search_by(|m| m.id.as_ref().cmp(id)).is_ok())
        .enumerate()
        .map(|(priority, model_id)| codex_model_descriptor(model_id, priority))
        .collect();

    Ok(Json(List {
        object: "list",
        data: models.iter().map(descriptor).collect(),
        models: codex_models,
    })
    .into_response())
}

fn visible_model<'a>(models: &'a [VisibleModel], id: &str) -> AppResult<&'a VisibleModel> {
    models
        .binary_search_by(|m| m.id.as_ref().cmp(id))
        .map(|i| &models[i])
        .map_err(|_| AppError::new(StatusCode::NOT_FOUND, "not_found", "model not found"))
}

async fn visible_models(
    state: &AppState,
    headers: &HeaderMap,
    mut auth: crate::auth::AuthResult,
) -> AppResult<Arc<[VisibleModel]>> {
    auth.max_multiplier =
        effective_max_multiplier(auth.max_multiplier, parse_max_multiplier_header(headers));
    let index =
        state.monoize_store.model_index().await.map_err(|e| {
            AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "provider_store_error", e)
        })?;
    let runtime = state.monoize_runtime.read().await;
    Ok(index.visible(auth, &runtime.compiled_global_model_redirects))
}

/// SE1e: the body-limit layer rejects an oversized `Content-Length` before any
/// handler runs, so its plain-text 413 is rendered natively here. Runs inside
/// the request-id layers, which supply the canonical id.
pub(crate) async fn native_body_limit_middleware(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let path = request.uri().path();
    let protocol = match path.strip_prefix("/api").unwrap_or(path) {
        "/v1/responses" | "/v1/codex/responses" => DownstreamProtocol::Responses,
        "/v1/chat/completions" => DownstreamProtocol::ChatCompletions,
        "/v1/messages" | "/v1/messages/count_tokens" => DownstreamProtocol::AnthropicMessages,
        _ if gemini::is_gemini_request(request.method(), path) => DownstreamProtocol::Gemini,
        _ => return next.run(request).await,
    };
    let request_id = request.headers().get("x-request-id").cloned();
    let response = next.run(request).await;
    // A handler's own 413 is already a native JSON error.
    let plain_text = response
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/plain"));
    if response.status() != StatusCode::PAYLOAD_TOO_LARGE || !plain_text {
        return response;
    }
    let err = AppError::new(
        StatusCode::PAYLOAD_TOO_LARGE,
        "request_too_large",
        "request body exceeds the configured size limit",
    );
    match protocol {
        DownstreamProtocol::Gemini => return gemini::error_response(err),
        DownstreamProtocol::Responses | DownstreamProtocol::ChatCompletions => {
            return err.into_response();
        }
        DownstreamProtocol::AnthropicMessages => {}
    }
    let request_id = request_id
        .as_ref()
        .and_then(|value| value.to_str().ok())
        .map(messages_wire_request_id)
        .unwrap_or_else(|| messages_wire_request_id(&uuid::Uuid::new_v4().to_string()));
    let mut response = anthropic_error_response(err, Some(&request_id));
    insert_messages_request_id_header(&mut response, &request_id);
    response
}

pub(crate) async fn create_response(
    State(state): State<AppState>,
    request: Request,
) -> AppResult<Response> {
    let headers = request.headers().clone();
    let auth = auth_tenant(&headers, &state).await?;
    let crate::payload::JsonBody(body) =
        crate::payload::JsonBody::from_request(request, &state).await?;
    create_response_inner(state, headers, auth, body, None).await
}

pub(crate) async fn create_response_prefer_websocket(
    state: AppState,
    headers: HeaderMap,
    body: Value,
    turn: crate::upstream_websocket::ResponsesWsTurn,
) -> AppResult<Response> {
    let auth = auth_tenant(&headers, &state).await?;
    create_response_inner(state, headers, auth, body, Some(turn)).await
}

async fn create_response_inner(
    state: AppState,
    headers: HeaderMap,
    mut auth: crate::auth::AuthResult,
    body: Value,
    ws_turn: Option<crate::upstream_websocket::ResponsesWsTurn>,
) -> AppResult<Response> {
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
        body.clone()
    } else {
        Value::Null
    });
    let (known, extra) = split_body(body, &URP_KNOWN_RESPONSE_FIELDS)?;
    let mut req = decode_urp_request(DownstreamProtocol::Responses, known, extra)?;
    apply_configured_model_redirects_to_model(&state, &mut req.model, &auth).await;
    ensure_model_allowed(&auth, &req.model)?;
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

    responses_history::prepare(&state, &auth, &mut req, ws_turn.as_ref()).await?;

    if req.stream.unwrap_or(false) {
        let downstream = DownstreamProtocol::Responses;
        return commit_forward_event_stream(
            downstream,
            request_id.clone(),
            StreamFraming::Sse(api_stream_keep_alive()),
            |commit| {
                forward_stream_typed(
                    StreamForwardRequest {
                        state: state.clone(),
                        auth: auth.clone(),
                        max_multiplier,
                        downstream,
                        request_id: request_id.clone(),
                        request_ip: request_ip.clone(),
                        capture: capture.clone(),
                        ws_turn,
                        commit,
                    },
                    req,
                    headers,
                )
            },
        )
        .await;
    }

    let session_id = extract_client_session_id(&headers);
    let task_state = std::sync::Arc::new(AdmittedRequestTaskState::new(std::time::Instant::now()));
    let watch = DownstreamGone(task_state.clone());
    let handle = crate::payload::spawn({
        let task_state = task_state.clone();
        async move {
            forward_nonstream_typed_with_task_state(
                NonstreamRequest {
                    state: &state,
                    auth: &auth,
                    max_multiplier,
                    downstream: DownstreamProtocol::Responses,
                    request_id,
                    request_ip,
                    capture,
                    task_state: Some(&task_state),
                },
                req,
                session_id,
            )
            .await
        }
    });
    let (value, forwarded_headers) = join_while_client_present(handle, watch).await?;
    let mut response = crate::payload::json_response(value);
    crate::error::append_forwarded_headers(&mut response, forwarded_headers);
    Ok(response)
}

pub(crate) async fn create_chat_completions(
    State(state): State<AppState>,
    request: Request,
) -> AppResult<Response> {
    let headers = request.headers().clone();
    let mut auth = auth_tenant(&headers, &state).await?;
    let crate::payload::JsonBody(body) =
        crate::payload::JsonBody::from_request(request, &state).await?;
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
    let (known, extra) = split_body(body, &URP_KNOWN_CHAT_FIELDS)?;
    let mut req = decode_urp_request(DownstreamProtocol::ChatCompletions, known, extra)?;
    apply_configured_model_redirects_to_model(&state, &mut req.model, &auth).await;
    ensure_model_allowed(&auth, &req.model)?;
    let max_multiplier = resolve_max_multiplier(&req, &headers, &auth);
    let request_ip = extract_client_ip(&headers);
    let capture = RequestCaptureContext {
        raw_input,
        session: capture_session,
    };
    if req.stream.unwrap_or(false) {
        let downstream = DownstreamProtocol::ChatCompletions;
        return commit_forward_event_stream(
            downstream,
            request_id.clone(),
            StreamFraming::Sse(api_stream_keep_alive()),
            |commit| {
                forward_stream_typed(
                    StreamForwardRequest {
                        state: state.clone(),
                        auth: auth.clone(),
                        max_multiplier,
                        downstream,
                        request_id: request_id.clone(),
                        request_ip: request_ip.clone(),
                        capture: capture.clone(),
                        ws_turn: None,
                        commit,
                    },
                    req,
                    headers,
                )
            },
        )
        .await;
    }
    let session_id = extract_client_session_id(&headers);
    let task_state = std::sync::Arc::new(AdmittedRequestTaskState::new(std::time::Instant::now()));
    let watch = DownstreamGone(task_state.clone());
    let handle = crate::payload::spawn({
        let task_state = task_state.clone();
        async move {
            forward_nonstream_typed_with_task_state(
                NonstreamRequest {
                    state: &state,
                    auth: &auth,
                    max_multiplier,
                    downstream: DownstreamProtocol::ChatCompletions,
                    request_id,
                    request_ip,
                    capture,
                    task_state: Some(&task_state),
                },
                req,
                session_id,
            )
            .await
        }
    });
    let (value, forwarded_headers) = join_while_client_present(handle, watch).await?;
    let mut response = crate::payload::json_response(value);
    crate::error::append_forwarded_headers(&mut response, forwarded_headers);
    Ok(response)
}

pub(crate) async fn create_messages(State(state): State<AppState>, request: Request) -> Response {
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

/// The canonical request id keyed by request logs: the (middleware-normalized) `x-request-id`.
pub(super) fn canonical_request_id(headers: &HeaderMap) -> String {
    extract_request_id(headers)
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| uuid::Uuid::new_v4().simple().to_string())
}

/// DM4b: Messages wire request ids carry the `req_` prefix of Anthropic request ids.
pub(super) fn messages_wire_request_id(canonical: &str) -> String {
    if canonical.starts_with("req_") {
        canonical.to_string()
    } else {
        format!("req_{canonical}")
    }
}

pub(super) fn insert_messages_request_id_header(response: &mut Response, request_id: &str) {
    if let Ok(value) = axum::http::HeaderValue::from_str(request_id) {
        response
            .headers_mut()
            .insert(axum::http::HeaderName::from_static("request-id"), value);
    }
}

async fn create_messages_inner(
    state: AppState,
    headers: HeaderMap,
    mut auth: crate::auth::AuthResult,
    body: Value,
    request_id: String,
) -> AppResult<Response> {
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
    let (known, extra) = split_body(body, &URP_KNOWN_MESSAGES_FIELDS)?;
    let mut req = decode_urp_request(DownstreamProtocol::AnthropicMessages, known, extra)?;
    req.context.anthropic_client_headers = anthropic_client_headers(&headers);
    apply_configured_model_redirects_to_model(&state, &mut req.model, &auth).await;
    ensure_model_allowed(&auth, &req.model)?;
    let max_multiplier = resolve_max_multiplier(&req, &headers, &auth);
    let request_ip = extract_client_ip(&headers);
    let capture = RequestCaptureContext {
        raw_input,
        session: capture_session,
    };
    if req.stream.unwrap_or(false) {
        let downstream = DownstreamProtocol::AnthropicMessages;
        return commit_forward_event_stream(
            downstream,
            request_id.clone(),
            StreamFraming::Sse(messages_stream_keep_alive()),
            |commit| {
                forward_stream_typed(
                    StreamForwardRequest {
                        state: state.clone(),
                        auth: auth.clone(),
                        max_multiplier,
                        downstream,
                        request_id: request_id.clone(),
                        request_ip: request_ip.clone(),
                        capture: capture.clone(),
                        ws_turn: None,
                        commit,
                    },
                    req,
                    headers,
                )
            },
        )
        .await;
    }
    let session_id = extract_client_session_id(&headers);
    let task_state = std::sync::Arc::new(AdmittedRequestTaskState::new(std::time::Instant::now()));
    let watch = DownstreamGone(task_state.clone());
    let handle = crate::payload::spawn({
        let task_state = task_state.clone();
        async move {
            forward_nonstream_typed_with_task_state(
                NonstreamRequest {
                    state: &state,
                    auth: &auth,
                    max_multiplier,
                    downstream: DownstreamProtocol::AnthropicMessages,
                    request_id,
                    request_ip,
                    capture,
                    task_state: Some(&task_state),
                },
                req,
                session_id,
            )
            .await
        }
    });
    let (value, forwarded_headers) = join_while_client_present(handle, watch).await?;
    let mut response = crate::payload::json_response(value);
    crate::error::append_forwarded_headers(&mut response, forwarded_headers);
    Ok(response)
}

fn anthropic_error_response(err: AppError, request_id: Option<&str>) -> Response {
    let request_id = request_id
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let body = anthropic_error_json(&err, &request_id);
    let err = err.into_inner();
    let mut response = (err.status, Json(body)).into_response();
    crate::error::append_forwarded_headers(&mut response, err.forwarded_headers);
    if let Ok(value) = axum::http::HeaderValue::from_str(&request_id) {
        response
            .headers_mut()
            .insert(axum::http::HeaderName::from_static("request-id"), value);
    }
    response
}

pub async fn create_embeddings(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> AppResult<Response> {
    let mut auth = auth_tenant(&headers, &state).await?;

    auth.client_session_ids = crate::client_sessions::collect(&headers, body.as_object());
    let obj = body.as_object().ok_or_else(|| {
        AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "body must be object",
        )
    })?;

    let mut logical_model = obj
        .get("model")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| AppError::new(StatusCode::BAD_REQUEST, "invalid_request", "missing model"))?
        .to_string();
    apply_configured_model_redirects_to_model(&state, &mut logical_model, &auth).await;
    ensure_model_allowed(&auth, &logical_model)?;

    let input = obj.get("input").ok_or_else(|| {
        AppError::new(StatusCode::BAD_REQUEST, "invalid_request", "missing input")
    })?;
    if !is_valid_embeddings_input(input) {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "input must be string or array of strings",
        ));
    }

    if let Some(encoding_format) = obj.get("encoding_format") {
        let encoding_format = encoding_format.as_str().ok_or_else(|| {
            AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "encoding_format must be 'float' or 'base64'",
            )
        })?;
        if encoding_format != "float" && encoding_format != "base64" {
            return Err(AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "encoding_format must be 'float' or 'base64'",
            ));
        }
    }

    let max_multiplier = resolve_max_multiplier_for_embeddings(&body, &headers, &auth);
    let started_at = std::time::Instant::now();
    let routing_stub =
        build_embeddings_routing_stub(&logical_model, max_multiplier, body.get("service_tier"));
    let mut attempts = build_monoize_attempts(&state, &routing_stub, &auth).await?;
    attach_client_session_id(&mut attempts, extract_client_session_id(&headers), None);
    forward_json_attempts(
        JsonForward {
            state: &state,
            auth: &auth,
            headers: &headers,
            logical_model: &logical_model,
            started_at,
            capture: None,
        },
        attempts,
        &EmbeddingsForward {
            body: &body,
            logical_model: &logical_model,
        },
    )
    .await
}

/// DE3, DE4, DE8: pass-through with `model` rewritten in both directions.
struct EmbeddingsForward<'a> {
    body: &'a Value,
    logical_model: &'a str,
}

impl JsonForwardEndpoint for EmbeddingsForward<'_> {
    fn upstream_request(&self, attempt: &MonoizeAttempt) -> AppResult<(&'static str, Value)> {
        let mut body = self.body.clone();
        if let Some(object) = body.as_object_mut() {
            object.insert(
                "model".to_string(),
                Value::String(attempt.upstream_model.clone()),
            );
        }
        Ok(("/v1/embeddings", body))
    }

    fn parse_usage(&self, upstream: &Value) -> Option<urp::Usage> {
        parse_usage_from_embeddings_object(upstream)
    }

    fn downstream_body(&self, _attempt: &MonoizeAttempt, mut upstream: Value) -> AppResult<Value> {
        if let Some(object) = upstream.as_object_mut() {
            object.insert(
                "model".to_string(),
                Value::String(self.logical_model.to_string()),
            );
        }
        Ok(upstream)
    }
}

const URP_KNOWN_RESPONSE_FIELDS: [&str; 13] = [
    "model",
    "input",
    "tools",
    "tool_choice",
    "stream",
    "include",
    "store",
    "conversation",
    "previous_response_id",
    "background",
    "max_output_tokens",
    "parallel_tool_calls",
    "max_multiplier",
];

const URP_KNOWN_CHAT_FIELDS: [&str; 8] = [
    "model",
    "messages",
    "tools",
    "tool_choice",
    "stream",
    "max_tokens",
    "parallel_tool_calls",
    "max_multiplier",
];

const URP_KNOWN_MESSAGES_FIELDS: [&str; 8] = [
    "model",
    "messages",
    "max_tokens",
    "stream",
    "tools",
    "tool_choice",
    "parallel_tool_calls",
    "max_multiplier",
];

#[derive(Clone, Debug)]
pub(crate) struct UrpRequest {
    pub(crate) requested_service_tier: Option<String>,
    pub(crate) requested_inference_geo: Option<String>,
    pub(crate) audio_output_format: Option<String>,
    pub(crate) model: String,
    pub(crate) max_multiplier: Option<Multiplier>,
    pub(crate) server_tool_usage_classes: Vec<String>,
    pub(crate) messages_custom_tool_names: HashSet<String>,
    pub(crate) affinity_explicit: Option<String>,
    pub(crate) affinity_prefix_hash: String,
}

#[derive(Debug, Default)]
struct RequestEncodingPolicy {
    budget_tiers: urp::reasoning::ReasoningBudgetTiers,
    tool_rules: urp::compat::ProtocolToolRules,
}

impl From<&crate::monoize_routing::MonoizeRuntimeConfig> for RequestEncodingPolicy {
    fn from(runtime: &crate::monoize_routing::MonoizeRuntimeConfig) -> Self {
        Self {
            budget_tiers: runtime.reasoning_budget_tiers,
            tool_rules: runtime.protocol_tool_rules.clone(),
        }
    }
}

#[derive(Debug)]
struct RequestEncodingSnapshot {
    catalog: Arc<urp::capabilities::CapabilityCatalog>,
    policy: RequestEncodingPolicy,
}

#[derive(Clone, Debug)]
struct MonoizeAttempt {
    priced_at: chrono::DateTime<chrono::Utc>,
    search_context_size: Option<String>,
    explicit_cache: bool,
    provider_id: String,
    provider_name: String,
    provider_type: ProviderType,
    channel_id: String,
    channel_name: String,
    base_url: String,
    api_key: String,
    logical_model: String,
    upstream_model: String,
    model_multiplier: Multiplier,
    requested_service_tier: Option<String>,
    requested_inference_geo: Option<String>,
    server_tool_usage_classes: Vec<String>,
    provider_transforms: Vec<TransformRuleConfig>,
    passive_failure_count_threshold: u32,
    passive_cooldown_seconds: u64,
    passive_window_seconds: u64,
    rate_limit_wait: Option<u64>,
    probe_interval: u64,
    recovery_mode: crate::monoize_routing::RecoveryMode,
    channel_max_retries: i32,
    channel_retry_interval_ms: u64,
    failure_classification_rules: crate::settings::CompiledFailureRules,
    circuit_breaker_enabled: bool,
    per_model_circuit_break: bool,
    provider_attempt_limit: Option<usize>,
    request_timeout_ms: u64,
    extra_fields_whitelist: Vec<String>,
    strip_cross_protocol_nested_extra: bool,
    /// MP-R7 (`model-pricing.spec.md`): the applicable `model_prices` row
    /// snapshot resolved at preflight. `None` means the attempt is an
    /// unpriced free settlement admitted under `allow_free_when_unpriced`.
    model_price: Option<crate::model_price_store::ModelPriceRecord>,
    /// MP-R1: the normalized pricing key recorded in the breakdown.
    pricing_model_key: String,
    /// MP-F1: effective free-settlement flags (Provider override else global).
    allow_free_when_unpriced: bool,
    allow_free_when_missing_usage: bool,
    /// MP-G1/MP-G3: `effective_groups[group_rank(provider)]`; `None` for
    /// system-originated internal traffic.
    billing_group_id: Option<String>,
    /// MP-G2: `billing_ratio` of the billing group's registry row.
    group_billing_ratio: Multiplier,
    affinity_key: Option<String>,
    affinity_key_hash: Option<String>,
    affinity_hit: Option<bool>,
    affinity_target: Option<String>,
    affinity_enabled: bool,
    affinity_idle_ttl_seconds: u64,
    affinity_failback_mode: crate::monoize_routing::AffinityFailbackMode,
    affinity_failback_delay_seconds: u64,
    routing_config_revision: u64,
    /// PX6: per-Channel egress proxy override (None = follow node-global).
    proxy_url: Option<String>,
    /// CP-INV-15: static upstream headers configured on the Channel.
    extra_headers: Option<std::collections::BTreeMap<String, String>>,
    /// CM-AFF-2: derive per-request session affinity for this Channel.
    session_affinity_auto: bool,
    /// WS2e: effective Responses WebSocket memory after replica overlay.
    websocket_supported: Option<bool>,
    pub(super) responses: crate::monoize_routing::ResponsesOptions,
    /// PC0: the override entry's or Channel's Chat dialect; only `chat_completion` attempts read it.
    chat_dialect: urp::encode::openai_chat::ChatDialect,
    channel_capability_patch: Option<urp::capabilities::CapabilityPatch>,
    encoding: Arc<RequestEncodingSnapshot>,
    capabilities: OnceLock<urp::capabilities::ResolvedModelCapabilities>,
    /// CM-AFF-1a/1b: client header or decoded-body conversation identifier.
    client_session_id: Option<String>,
    /// CM-AFF-2 rule 2: `mono-*` digest of instructions plus the first two
    /// input nodes, computed from the decoded request so tool lists cannot
    /// split one conversation across upstream instances.
    derived_session_affinity: Option<String>,
    /// CM-AFF-4: the effective session-cache identifier sent upstream as
    /// `x-session-affinity` and `x-opencode-session`, for request-log
    /// persistence.
    session_affinity_value: Option<String>,
    /// PM8/PM8h: downstream `/v1/messages` headers, sent only when the attempt targets `messages`.
    client_anthropic_headers: urp::AnthropicClientHeaders,
    /// RTA-6c: `scheme://host:port` from Channel `base_url`, when parseable.
    origin_key: Option<String>,
    /// Enabled positive-weight Channels of this Provider that share `origin_key`.
    origin_peers: Option<Arc<[OriginPeer]>>,
}

impl MonoizeAttempt {
    fn resolved_capabilities(
        &self,
    ) -> Option<(
        urp::ProviderProtocol,
        &urp::capabilities::ResolvedModelCapabilities,
    )> {
        let protocol = provider_type_protocol(self.provider_type)?;
        let caps = self.capabilities.get_or_init(|| {
            self.encoding
                .catalog
                .resolve(
                    protocol,
                    Some(self.chat_dialect),
                    &self.upstream_model,
                    self.channel_capability_patch.as_ref(),
                )
                .capabilities
        });
        Some((protocol, caps))
    }

    fn supports_explicit_cache_breakpoints(&self) -> bool {
        self.resolved_capabilities()
            .is_some_and(|(_, caps)| caps.supports_explicit_cache_breakpoints)
    }

    fn chat_wire_paths(&self) -> Option<urp::capabilities::ChatWirePaths> {
        if self.provider_type != ProviderType::ChatCompletion {
            return None;
        }
        self.resolved_capabilities()?.1.chat_wire_paths()
    }
}

#[derive(Clone, Debug)]
struct OriginPeer {
    channel_id: String,
    recovery_mode: crate::monoize_routing::RecoveryMode,
    probe_interval: u64,
}

fn reasoning_envelope_provider_type(provider_type: ProviderType) -> &'static str {
    match provider_type {
        ProviderType::Responses => "responses",
        ProviderType::ChatCompletion => "chat_completion",
        ProviderType::Messages => "messages",
        ProviderType::Gemini => "gemini",
        ProviderType::OpenaiImage => "openai_image",
        ProviderType::OpenrouterImage => "openrouter_image",
        ProviderType::Replicate => "replicate",
        ProviderType::SystemOne => "system_one",
        ProviderType::OpenaiDecisions => "openai_decisions",
        ProviderType::Group => "group",
    }
}

fn reasoning_envelope_io_error(error: std::io::Error) -> AppError {
    AppError::new(
        StatusCode::INSUFFICIENT_STORAGE,
        "payload_spool_failed",
        error.to_string(),
    )
}

#[derive(Clone, Debug, serde::Serialize)]
struct TriedProvider {
    attempt_number: u32,
    provider_id: String,
    channel_id: String,
    provider_name: String,
    channel_name: String,
    /// SAN-5: unmasked, truncated internal detail persisted to
    /// `tried_providers_json` (RL17). Admins read it verbatim; non-admin
    /// dashboard reads mask it at read time (SAN-14).
    error: String,
    /// SAN-5: client-facing text used by the exhausted downstream error.
    /// Never persisted.
    #[serde(skip)]
    client_error: String,
    /// SE1d: `FWD` of this attempt's upstream response. Never persisted.
    #[serde(skip)]
    forwarded_headers: crate::error::ForwardedHeaders,
    /// RTA-8b: the code the upstream reported, without the local fallback that
    /// `upstream_code` applies. Never persisted.
    #[serde(skip)]
    reported_upstream_code: Option<String>,
    upstream_status: Option<u16>,
    upstream_code: Option<String>,
    upstream_type: Option<String>,
    upstream_param: Option<String>,
    duration_ms: Option<u64>,
    #[serde(skip)]
    target_capability: bool,
}

impl TriedProvider {
    fn from_app_error(
        attempt_number: u32,
        attempt: &MonoizeAttempt,
        app_err: &AppError,
        duration_ms: Option<u64>,
        mask_sensitive_info: bool,
    ) -> Self {
        Self {
            attempt_number,
            provider_id: attempt.provider_id.clone(),
            channel_id: attempt.channel_id.clone(),
            provider_name: attempt.provider_name.clone(),
            channel_name: attempt.channel_name.clone(),
            // SAN-5: `error` is the unmasked internal detail. Attempt
            // failures can also come from response-decoding AppErrors that
            // never pass through `upstream_error_to_app`, so `client_error`
            // masks unconditionally when masking is enabled (idempotent)
            // while `error` keeps the raw text for admin-tier request-log
            // reads. SAN-CFG5 item 1: masking off makes `MASK` the identity.
            error: app_err
                .internal_message
                .clone()
                .unwrap_or_else(|| crate::error_sanitize::truncate_error_detail(&app_err.message)),
            client_error: crate::error_sanitize::maybe_mask_sensitive_text(
                &app_err.message,
                mask_sensitive_info,
            ),
            forwarded_headers: app_err.forwarded_headers.clone(),
            reported_upstream_code: app_err
                .upstream_code
                .clone()
                .filter(|code| !code.is_empty()),
            upstream_status: Some(app_err.upstream_status.unwrap_or(app_err.status.as_u16())),
            upstream_code: Some(
                app_err
                    .upstream_code
                    .clone()
                    .unwrap_or_else(|| app_err.code.clone()),
            ),
            upstream_type: app_err.upstream_type.clone(),
            upstream_param: app_err.upstream_param.clone(),
            duration_ms,
            target_capability: app_err.target_capability,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum DownstreamProtocol {
    Responses,
    ChatCompletions,
    AnthropicMessages,
    Gemini,
}

impl DownstreamProtocol {
    pub(crate) fn protocol(self) -> urp::ProviderProtocol {
        match self {
            Self::Responses => urp::ProviderProtocol::Responses,
            Self::ChatCompletions => urp::ProviderProtocol::ChatCompletion,
            Self::AnthropicMessages => urp::ProviderProtocol::Messages,
            Self::Gemini => urp::ProviderProtocol::Gemini,
        }
    }

    pub(crate) fn is_same_family(self, upstream: ProviderType) -> bool {
        provider_type_protocol(upstream) == Some(self.protocol())
    }
}

/// Capture context for one downstream request. `raw_input` holds the parsed
/// downstream body only when a capture session actually started; otherwise it
/// is `Value::Null` so the normal (capture-off) path never deep-clones the
/// request body. The `Arc` keeps the per-attempt context clones cheap.
#[derive(Clone)]
pub(crate) struct RequestCaptureContext {
    raw_input: Arc<Value>,
    session: Option<RequestCaptureSession>,
}

impl RequestCaptureContext {
    /// Persists the active capture session, if any, with the final upstream
    /// usage and whether an upstream error was seen.
    async fn persist(&self, upstream_usage: Option<&urp::Usage>, upstream_error_seen: bool) {
        if let Some(session) = &self.session {
            session
                .persist_with_result(upstream_usage, upstream_error_seen)
                .await;
        }
    }
}

/// XTRA-5a: the downstream wire family when an upstream response must have its
/// foreign passthrough state removed. Image and media provider output carries
/// only metadata that the Image API and media encoders consume.
pub(super) fn foreign_response_target(
    downstream: DownstreamProtocol,
    provider_type: ProviderType,
) -> Option<urp::ProviderProtocol> {
    let wire_family = matches!(
        provider_type,
        ProviderType::Responses
            | ProviderType::ChatCompletion
            | ProviderType::Messages
            | ProviderType::Gemini
    );
    (wire_family && !downstream.is_same_family(provider_type)).then(|| downstream.protocol())
}

pub(crate) fn provider_type_protocol(provider_type: ProviderType) -> Option<urp::ProviderProtocol> {
    match provider_type {
        ProviderType::Responses => Some(urp::ProviderProtocol::Responses),
        ProviderType::ChatCompletion => Some(urp::ProviderProtocol::ChatCompletion),
        ProviderType::Messages => Some(urp::ProviderProtocol::Messages),
        ProviderType::Gemini => Some(urp::ProviderProtocol::Gemini),
        ProviderType::OpenaiImage => Some(urp::ProviderProtocol::OpenaiImage),
        ProviderType::OpenrouterImage => Some(urp::ProviderProtocol::OpenrouterImage),
        ProviderType::Replicate => Some(urp::ProviderProtocol::Replicate),
        ProviderType::SystemOne | ProviderType::OpenaiDecisions | ProviderType::Group => None,
    }
}

#[derive(Clone, Debug, Default, serde::Serialize)]
pub(crate) struct StreamTerminalDiagnostics {
    pub(crate) saw_done_sentinel: bool,
    pub(crate) terminal_event: Option<String>,
    pub(crate) terminal_finish_reason: Option<String>,
    pub(crate) synthetic_terminal_emitted: bool,
    pub(crate) terminal_error: Option<StreamTerminalError>,
    #[serde(skip)]
    upstream_error_code: Option<String>,
    #[serde(skip)]
    upstream_error_type: Option<String>,
    #[serde(skip)]
    reported_error: upstream::UpstreamErrorFields,
    #[serde(skip)]
    upstream_response: upstream::FailureResponse,
}

impl StreamTerminalDiagnostics {
    fn upstream_error_fields(&self) -> (Option<&str>, Option<&str>) {
        let diagnostic = self.terminal_error.as_ref();
        (
            self.upstream_error_code
                .as_deref()
                .or_else(|| diagnostic.map(|error| error.code.as_str())),
            self.upstream_error_type
                .as_deref()
                .or_else(|| diagnostic.and_then(|error| error.error_type.as_deref())),
        )
    }

    fn failure_class(
        &self,
        rules: &crate::settings::CompiledFailureRules,
        built_in_status: u16,
    ) -> Option<RetryableFailureClass> {
        self.reported_error
            .classify(rules, self.upstream_response.status())
            .or_else(|| {
                let (code, error_type) = self.upstream_error_fields();
                classify_channel_health_failure(Some(built_in_status), code, error_type)
            })
    }

    fn apply_failure_evidence(&mut self, error: &mut AppError) {
        error.actual_upstream_status = self.upstream_response.status();
        if self.reported_error.is_reported() {
            error.reported_error = std::mem::take(&mut self.reported_error);
        }
    }
}

#[derive(Clone, Debug, serde::Serialize)]
pub(crate) struct StreamTerminalError {
    pub(crate) code: String,
    pub(crate) message: String,
    pub(crate) http_status: u16,
    pub(crate) error_type: Option<String>,
    pub(crate) param: Option<String>,
}

#[derive(Default)]
pub(crate) struct StreamRuntimeMetrics {
    ttfb_ms: Option<u64>,
    usage: Option<urp::Usage>,
    response_id: Option<String>,
    response_billing_fields: ResponseBillingFields,
    response_model: Option<String>,
    response_model_terminal: bool,
    terminal: StreamTerminalDiagnostics,
    pub(crate) estimated_output_tokens: u64,
    // Feeds the usage-less billing estimate only; TPS is derived at display
    // time from `output_tokens`, `duration_ms`, and `ttfb_ms` (request-logs
    // spec FL4a).
    visible_output_bytes: u64,
}

async fn auth_tenant(headers: &HeaderMap, state: &AppState) -> AppResult<crate::auth::AuthResult> {
    auth_tenant_with_gemini_key(headers, state, None).await
}

/// AK1: `gemini_key` is the Gemini-endpoint credential, from `x-goog-api-key` or the `key`
/// query pair, tried after `Authorization` and `x-api-key`.
async fn auth_tenant_with_gemini_key(
    headers: &HeaderMap,
    state: &AppState,
    gemini_key: Option<&str>,
) -> AppResult<crate::auth::AuthResult> {
    let token = if let Some(auth_header) = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
    {
        auth_header.strip_prefix("Bearer ").ok_or_else(|| {
            AppError::new(StatusCode::UNAUTHORIZED, "unauthorized", "invalid auth")
        })?
    } else if let Some(api_key) = headers
        .get("x-api-key")
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
        .or(gemini_key)
    {
        api_key
    } else if headers
        .get("x-monoize-internal-source")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value == "playground")
    {
        return authenticate_playground_session(headers, state).await;
    } else {
        return Err(AppError::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "missing auth",
        ));
    };

    let auth_result = state
        .auth
        .authenticate_token(token, Some(&state.user_store))
        .await
        .ok_or_else(|| AppError::new(StatusCode::UNAUTHORIZED, "unauthorized", "invalid token"))?;
    check_ip_whitelist(&auth_result, headers)?;
    Ok(auth_result)
}

fn playground_group_permitted(
    user_role_admin: bool,
    user_group_id: &str,
    group: &crate::users::Group,
) -> bool {
    user_role_admin || group.user_selectable || group.id == user_group_id
}

fn order_playground_auto_groups(user_group_id: &str, permitted_ids: &[String]) -> Vec<String> {
    let mut ordered = Vec::new();
    // Prefer the user's current group. Later groups remain eligible, so a model
    // absent from the first group can still route through a later group.
    if permitted_ids.iter().any(|id| id == user_group_id) {
        ordered.push(user_group_id.to_string());
    }
    for id in permitted_ids {
        if !ordered.iter().any(|existing| existing == id) {
            ordered.push(id.clone());
        }
    }
    ordered
}

async fn playground_plan_ceiling(
    state: &AppState,
    user_id: &str,
) -> AppResult<Option<Vec<String>>> {
    state
        .user_store
        .get_active_billing_plan_group_ids(user_id)
        .await
        .map_err(|error| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", error))
}

fn playground_group_forbidden(message: &'static str) -> AppError {
    AppError::new(StatusCode::FORBIDDEN, "playground_group_forbidden", message)
}

async fn authenticate_playground_session(
    headers: &HeaderMap,
    state: &AppState,
) -> AppResult<crate::auth::AuthResult> {
    let user = crate::dashboard_handlers::session_helpers::get_current_user(headers, state).await?;
    let selected_group = match headers.get("x-monoize-playground-group") {
        Some(value) => Some(
            value
                .to_str()
                .map_err(|_| {
                    AppError::new(
                        StatusCode::BAD_REQUEST,
                        "invalid_playground_group",
                        "playground group header is not valid text",
                    )
                })?
                .trim()
                .to_string(),
        )
        .filter(|value| !value.is_empty()),
        None => None,
    };

    let groups = state.user_store.list_groups().await.map_err(|error| {
        AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", error)
    })?;
    let ceiling = playground_plan_ceiling(state, &user.id).await?;
    let admin = user.role.can_manage_users();
    let within_ceiling = |group_id: &str| {
        ceiling
            .as_ref()
            .is_none_or(|ids| ids.iter().any(|id| id == group_id))
    };

    let effective_groups = if let Some(selected) = selected_group {
        let group = groups
            .iter()
            .find(|group| group.id == selected)
            .ok_or_else(|| playground_group_forbidden("playground routing group is unavailable"))?;
        if !playground_group_permitted(admin, &user.group_id, group) {
            return Err(playground_group_forbidden(
                "playground routing group is not selectable",
            ));
        }
        if !within_ceiling(&selected) {
            return Err(playground_group_forbidden(
                "playground routing group is outside the billing plan",
            ));
        }
        vec![selected]
    } else {
        let permitted_ids: Vec<String> = groups
            .iter()
            .filter(|group| {
                playground_group_permitted(admin, &user.group_id, group)
                    && within_ceiling(&group.id)
            })
            .map(|group| group.id.clone())
            .collect();
        let ordered = order_playground_auto_groups(&user.group_id, &permitted_ids);
        if ordered.is_empty() {
            return Err(playground_group_forbidden(
                "playground routing group is unavailable",
            ));
        }
        ordered
    };

    Ok(crate::auth::AuthResult {
        client_session_ids: Vec::new(),
        tenant_id: user.id.clone(),
        user_id: Some(user.id),
        username: Some(user.username),
        user_role: user.role,
        internal_source: Some(crate::auth::InternalRequestSource::Playground),
        api_key_id: None,
        api_key_name: None,
        max_multiplier: None,
        transforms: Vec::new(),
        model_redirects: Vec::new(),
        effective_groups: Some(effective_groups),
        model_limits_enabled: false,
        model_limits: Vec::new(),
        ip_whitelist: Vec::new(),
        sub_account_enabled: false,
        sub_account_balance_nano: "0".to_string(),
        reasoning_envelope_enabled: true,
        request_capture_mode: crate::users::RequestCaptureMode::Off,
        request_capture_retention: crate::users::RequestCaptureRetention::default(),
    })
}

async fn ensure_balance_before_forward(
    state: &AppState,
    auth: &crate::auth::AuthResult,
) -> AppResult<()> {
    if state.node.is_replica() {
        // M7: replica preflight subtracts locally unshipped charges.
        return ensure_replica_can_spend(state, auth).await;
    }
    if auth.sub_account_enabled {
        let Some(api_key_id) = auth.api_key_id.as_deref() else {
            return Ok(());
        };
        return match state
            .user_store
            .ensure_sub_account_can_spend(api_key_id)
            .await
        {
            Ok(()) => Ok(()),
            Err(err) => match err.kind {
                BillingErrorKind::InsufficientBalance => Err(AppError::new(
                    StatusCode::PAYMENT_REQUIRED,
                    "insufficient_balance",
                    "insufficient balance",
                )),
                BillingErrorKind::NotFound => Err(AppError::new(
                    StatusCode::UNAUTHORIZED,
                    "unauthorized",
                    "api key not found",
                )),
                _ => Err(AppError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal_error",
                    err.message,
                )),
            },
        };
    }
    let Some(user_id) = auth.user_id.as_deref() else {
        return Ok(());
    };
    match state.user_store.ensure_user_can_spend(user_id).await {
        Ok(()) => Ok(()),
        Err(err) => match err.kind {
            BillingErrorKind::InsufficientBalance => Err(AppError::new(
                StatusCode::PAYMENT_REQUIRED,
                "insufficient_balance",
                "insufficient balance",
            )),
            BillingErrorKind::NotFound => Err(AppError::new(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "user not found",
            )),
            _ => Err(AppError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal_error",
                err.message,
            )),
        },
    }
}

/// The balance gate applies when any candidate attempt can settle a positive
/// charge: a priced model row, or requested server tools that carry tool
/// charges even in a free settlement (MP-F2, MP-T9).
fn attempts_require_balance(attempts: &[MonoizeAttempt]) -> bool {
    attempts.iter().any(|attempt| {
        attempt.model_price.is_some() || !attempt.server_tool_usage_classes.is_empty()
    })
}

async fn ensure_balance_before_forward_for_attempts(
    state: &AppState,
    auth: &crate::auth::AuthResult,
    attempts: &[MonoizeAttempt],
) -> AppResult<()> {
    if !attempts_require_balance(attempts) {
        return Ok(());
    }
    if let (Some(user_id), Some(api_key_id)) = (auth.user_id.as_deref(), auth.api_key_id.as_deref())
    {
        let billing_groups = attempts
            .iter()
            .map(|attempt| attempt.billing_group_id.clone())
            .collect::<Option<Vec<_>>>();
        if let Some(mut billing_groups) = billing_groups {
            billing_groups.sort();
            billing_groups.dedup();
            let pending = if state.node.is_replica() {
                state.metering.as_ref().map_or(0, |metering| {
                    metering.pending().outstanding(if auth.sub_account_enabled {
                        api_key_id
                    } else {
                        user_id
                    })
                })
            } else {
                0
            };
            if state
                .user_store
                .has_plan_capacity_for_groups(user_id, Some(api_key_id), &billing_groups, pending)
                .await
                .map_err(|error| {
                    AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", error)
                })?
            {
                return Ok(());
            }
        }
    }
    ensure_balance_before_forward(state, auth).await
}

/// M7: effective-balance preflight for replicas. Mirrors the primary's
/// `ensure_user_can_spend` / `ensure_sub_account_can_spend` semantics while
/// subtracting charges that are still queued for shipment to the primary.
async fn ensure_replica_can_spend(
    state: &AppState,
    auth: &crate::auth::AuthResult,
) -> AppResult<()> {
    let Some(metering) = state.metering.as_ref() else {
        return Ok(());
    };
    let outstanding_for = |subject: &str| metering.pending().outstanding(subject);
    if auth.sub_account_enabled {
        if let Some(api_key_id) = auth.api_key_id.as_deref() {
            let key = state
                .user_store
                .get_api_key_by_id(api_key_id)
                .await
                .map_err(|err| {
                    AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", err)
                })?
                .ok_or_else(|| {
                    AppError::new(
                        StatusCode::UNAUTHORIZED,
                        "unauthorized",
                        "api key not found",
                    )
                })?;
            if key.sub_account_enabled {
                let stored: i128 = key.sub_account_balance_nano.trim().parse().map_err(|err| {
                    AppError::new(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "internal_error",
                        format!("invalid stored sub-account balance: {err}"),
                    )
                })?;
                let effective = stored - outstanding_for(api_key_id);
                if effective <= 0 {
                    return Err(AppError::new(
                        StatusCode::PAYMENT_REQUIRED,
                        "insufficient_balance",
                        "insufficient balance",
                    ));
                }
                return Ok(());
            }
            // Not sub-account-enabled: charges fall back to the owning user row.
            return ensure_replica_user_can_spend(state, &key.user_id, outstanding_for).await;
        }
        return Ok(());
    }
    let Some(user_id) = auth.user_id.as_deref() else {
        return Ok(());
    };
    ensure_replica_user_can_spend(state, user_id, outstanding_for).await
}

async fn ensure_replica_user_can_spend(
    state: &AppState,
    user_id: &str,
    outstanding_for: impl Fn(&str) -> i128,
) -> AppResult<()> {
    let balance = state
        .user_store
        .get_user_balance_uncached(user_id)
        .await
        .map_err(|err| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", err))?
        .ok_or_else(|| AppError::new(StatusCode::UNAUTHORIZED, "unauthorized", "user not found"))?;
    if balance.balance_unlimited {
        return Ok(());
    }
    let effective = balance.balance_nano_usd - outstanding_for(user_id);
    if effective <= 0 {
        return Err(AppError::new(
            StatusCode::PAYMENT_REQUIRED,
            "insufficient_balance",
            "insufficient balance",
        ));
    }
    Ok(())
}

fn split_body(value: Value, known_keys: &[&str]) -> AppResult<(Value, Map<String, Value>)> {
    let Value::Object(obj) = value else {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "body must be object",
        ));
    };
    let mut known = Map::new();
    let mut extra = Map::new();
    for (key, value) in obj {
        if known_keys.contains(&key.as_str()) {
            known.insert(key, value);
        } else {
            extra.insert(key, value);
        }
    }
    Ok((Value::Object(known), extra))
}

fn parse_positive_multiplier(value: &str) -> Option<Multiplier> {
    value
        .parse()
        .ok()
        .filter(|multiplier: &Multiplier| multiplier.is_positive())
}

fn parse_max_multiplier_header(headers: &HeaderMap) -> Option<Multiplier> {
    headers
        .get("x-max-multiplier")
        .and_then(|v| v.to_str().ok())
        .and_then(parse_positive_multiplier)
}
