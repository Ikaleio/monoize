mod account_balance;
mod anthropic_models;
mod attempts;
mod auth_preflight;
mod billing;
mod caller;
pub(crate) mod channel_probe;
mod client_error;
mod codex_models;
mod count_tokens;
mod decisions;
mod downstream;
mod exchange;
pub(crate) mod gemini;
pub(crate) mod helpers;
pub(crate) mod image_api;
mod incoming;
mod json_forward;
mod request_logging;
pub(crate) mod responses_history;
mod responses_websocket;
pub(crate) mod routing;
mod typed_http;
pub(crate) mod urp_endpoint;
pub(crate) mod usage;

use crate::app::AppState;
use crate::config::{ProviderAuthConfig, ProviderAuthType, ProviderConfig, ProviderType};
use crate::error::{AppError, AppResult};
use crate::exact_decimal::Multiplier;
use crate::monoize_routing::{
    MonoizeProvider, MonoizeRuntimeConfig, VisibleModel, redirect_target,
};
use crate::payload::sse::WireEvent as Event;
use crate::request_capture::RequestCaptureSession;
use crate::transforms::TransformRuleConfig;
use crate::upstream::{self, UpstreamCallError, UpstreamErrorKind};
use crate::urp;
use crate::users::{
    BillingErrorKind, InsertRequestLog, REQUEST_LOG_STATUS_CLIENT_GONE, REQUEST_LOG_STATUS_ERROR,
    REQUEST_LOG_STATUS_SUCCESS,
};
use axum::Json;
use axum::extract::{FromRequest, Request, State, rejection::JsonRejection};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

use crate::settings::RetryableFailureClass;
use attempts::*;
use auth_preflight::*;
use billing::*;
use caller::Caller;
use helpers::*;
use json_forward::*;
pub(crate) use request_logging::apply_usage_fields;
use request_logging::*;
use routing::*;
use usage::*;

pub use account_balance::{codex_usage, deepseek_user_balance};
pub use count_tokens::count_messages_tokens;
pub use decisions::{create_decisions, create_system_one};
pub use responses_websocket::responses_websocket;
pub(crate) use typed_http::{
    create_chat_completions, create_messages, create_response, create_response_prefer_websocket,
};

fn ensure_model_allowed(auth: &crate::auth::AuthResult, logical_model: &str) -> AppResult<()> {
    if auth.allows_model(logical_model) {
        return Ok(());
    }
    Err(AppError::new(
        StatusCode::FORBIDDEN,
        "model_not_allowed",
        format!("model '{logical_model}' is not allowed for this API key or subscription plan"),
    ))
}

/// The first matching API-key rule wins; global rules apply only when no
/// API-key rule matched.
fn apply_configured_model_redirects_to_model(
    state: &AppState,
    model: &mut String,
    auth: &crate::auth::AuthResult,
) {
    if let Some(target) = redirect_target(model, &auth.model_redirects) {
        target.clone_into(model);
        return;
    }
    let runtime = &state.request_config().runtime;
    if let Some(target) = redirect_target(model, &runtime.compiled_global_model_redirects) {
        target.clone_into(model);
    }
}

pub async fn metrics(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    auth_tenant(&headers, &state).await?;
    Ok(state.metrics.render())
}

fn api_stream_keep_alive() -> &'static [u8] {
    crate::payload::sse::HEARTBEAT
}

fn messages_stream_keep_alive() -> &'static [u8] {
    crate::payload::sse::PING
}

/// Lists visible models or returns the requested model in the client's protocol.
pub async fn list_models(
    State(state): State<AppState>,
    headers: HeaderMap,
    uri: axum::http::Uri,
    model: Option<axum::extract::Path<String>>,
) -> AppResult<Response> {
    let state = state.for_request().await;
    // Both protocols accept x-api-key, so only protocol headers select Anthropic.
    let anthropic =
        headers.contains_key("anthropic-version") || headers.contains_key("anthropic-beta");
    let result = discover_models(&state, &headers, &uri, model.map(|path| path.0), anthropic).await;
    if !anthropic {
        return result;
    }
    let request_id = messages_wire_request_id(&canonical_request_id(&headers));
    let mut response = result.unwrap_or_else(|err| {
        error_response(
            DownstreamProtocol::AnthropicMessages,
            err,
            Some(&request_id),
        )
    });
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
    if model.is_none()
        && let Some(key) = auth.passthrough_api_key.as_deref()
        && let Some(source) = state
            .lite
            .as_ref()
            .and_then(|lite| lite.model_list_upstream())
    {
        return source.fetch(key, headers, uri).await;
    }
    let codex_context = (!anthropic
        && model.is_none()
        && !state.request_config().runtime.codex_model_ids.is_empty())
    .then(|| codex_models::CodexDiscoveryContext {
        effective_groups: auth.effective_groups.clone(),
        max_multiplier: effective_max_multiplier(
            auth.max_multiplier,
            parse_max_multiplier_header(headers),
        ),
    });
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

    let codex_models = match codex_context {
        Some(ctx) => codex_models::build_models(state, &models, ctx).await?,
        None => Vec::new(),
    };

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
    let group_ratios = state
        .request_config()
        .group_ratios
        .get_or_try_init(|| state.group_billing_ratios())
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;
    let runtime = &state.request_config().runtime;
    Ok(index.visible(
        auth,
        &runtime.compiled_global_model_redirects,
        group_ratios.as_ref(),
    ))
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
        "/v1/urp" => DownstreamProtocol::Urp,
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
    let request_id = request_id.as_ref().and_then(|value| value.to_str().ok());
    let request_id = match request_id {
        Some(id) => messages_wire_request_id(id),
        None => messages_wire_request_id(&uuid::Uuid::new_v4().to_string()),
    };
    error_response(protocol, err, Some(&request_id))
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
    if !response.headers().contains_key("request-id")
        && let Ok(value) = axum::http::HeaderValue::from_str(request_id)
    {
        response.headers_mut().insert("request-id", value);
    }
}

pub async fn create_embeddings(
    State(state): State<AppState>,
    uri: axum::http::Uri,
    headers: HeaderMap,
    body: Result<Json<Value>, JsonRejection>,
) -> AppResult<Response> {
    let Json(body) = body?;
    let state = state
        .with_client_wire(ProviderType::ChatCompletion, &uri, &headers)
        .for_request()
        .await;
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
    apply_configured_model_redirects_to_model(&state, &mut logical_model, &auth);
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

    let max_multiplier = resolve_max_multiplier_header(&headers, &auth);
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

#[derive(Clone, Debug)]
pub(crate) struct RequestRoutingMeta {
    pub(crate) requested_service: urp::Service,
    pub(crate) model: String,
    pub(crate) max_multiplier: Option<Multiplier>,
    /// See [`crate::settlement::requested_tools`].
    pub(crate) requested_tools: Vec<&'static str>,
    pub(crate) affinity_explicit: Option<String>,
    pub(crate) affinity_prefix_hash: String,
    pub(crate) responses_ws_policy: ResponsesWsRoutePolicy,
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
    /// See [`AppErrorBody::reported`](crate::error::AppErrorBody::reported). Never persisted.
    #[serde(skip)]
    reported: Option<Box<crate::urp::ApiError>>,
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
            reported: app_err.reported.clone(),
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

use client_error::error_body;
pub(crate) use client_error::error_response;
pub(crate) use downstream::DownstreamProtocol;
pub(crate) use incoming::{AnthropicHeaders, Incoming};

/// Capture context for one downstream request. `raw_input` holds the parsed
/// downstream body only when a capture session actually started; otherwise it
/// is `Value::Null` so the normal (capture-off) path never deep-clones the
/// request body.
#[derive(Default)]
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
