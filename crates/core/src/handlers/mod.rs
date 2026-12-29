mod anthropic_models;
mod attempts;
mod auth_preflight;
mod caller;
pub mod channel_probe;
mod client_error;
mod codex_models;
mod count_tokens;
mod decisions;
mod downstream;
mod embeddings;
mod exchange;
pub mod gemini;
pub(crate) mod helpers;
pub(crate) mod image_api;
mod incoming;
mod json_forward;
mod model_discovery;
pub(crate) mod responses_history;
mod responses_websocket;
pub mod routing;
mod typed_http;
pub(crate) mod urp_endpoint;
pub(crate) mod usage;

use crate::config::{ProviderAuthConfig, ProviderAuthType, ProviderConfig, ProviderType};
use crate::error::{AppError, AppResult};
use crate::exact_decimal::Multiplier;
use crate::gateway::Gateway;
use crate::monoize_routing::{
    MonoizeProvider, MonoizeRuntimeConfig, VisibleModel, redirect_target,
};
use crate::payload::sse::WireEvent as Event;
use crate::transforms::TransformRuleConfig;
use crate::upstream::{self, UpstreamCallError, UpstreamErrorKind};
use crate::urp;
use axum::Json;
use axum::extract::{FromRequest, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

use crate::gateway::host::*;
use crate::monoize_routing::failures::RetryableFailureClass;
pub use attempts::MonoizeAttempt;
use attempts::*;
pub use auth_preflight::auth_tenant;
use auth_preflight::auth_tenant_with_gemini_key;
use caller::Caller;
pub use codex_models::codex_catalog;
use helpers::*;
use json_forward::*;
pub use model_discovery::{ModelProfile, model_profile, model_profiles};
use routing::*;
use usage::*;

pub(crate) use count_tokens::count_messages_tokens;
pub(crate) use decisions::{create_decisions, create_gemini_decisions, create_system_one};
pub(crate) use embeddings::create_embeddings;
pub use exchange::codecs::{decode_response, stream_decoder};
pub(crate) use responses_websocket::responses_websocket;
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
    state: &Gateway,
    model: &mut String,
    auth: &mut crate::auth::AuthResult,
    kind: Option<crate::monoize_routing::redirects::RequestKind>,
) {
    let target = redirect_target(model, &auth.model_redirects, kind).or_else(|| {
        let runtime = &state.request_config().runtime;
        redirect_target(model, &runtime.compiled_global_model_redirects, kind)
    });
    if let Some(target) = target.filter(|target| *target != model.as_str()) {
        auth.requested_model = Some(std::mem::replace(model, target.to_owned()));
    }
}

pub async fn metrics(
    State(state): State<Gateway>,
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
pub(crate) async fn list_models(
    State(state): State<Gateway>,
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
    state: &Gateway,
    headers: &HeaderMap,
    uri: &axum::http::Uri,
    model: Option<String>,
    anthropic: bool,
) -> AppResult<Response> {
    let auth = auth_tenant(headers, state).await?;
    if model.is_none()
        && let Some(key) = auth.passthrough_api_key.as_deref()
        && let Some(answer) = state.host.model_list(key, headers, uri, false).await
    {
        return answer;
    }
    let codex_context = (!anthropic
        && model.is_none()
        && !state.request_config().runtime.codex_model_ids.is_empty())
    .then(|| model_discovery::Access::new(&auth, headers));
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
        .map_err(|_| model_not_found())
}

fn model_not_found() -> AppError {
    AppError::new(StatusCode::NOT_FOUND, "not_found", "model not found")
}

async fn visible_models(
    state: &Gateway,
    headers: &HeaderMap,
    mut auth: crate::auth::AuthResult,
) -> AppResult<Arc<[VisibleModel]>> {
    auth.max_multiplier = resolve_max_multiplier_header(headers, &auth);
    let catalog = state
        .request_routes()
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "provider_store_error", e))?;
    let group_ratios = state
        .request_config()
        .session
        .group_ratios()
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;
    let runtime = &state.request_config().runtime;
    Ok(catalog
        .models
        .visible(auth, &runtime.compiled_global_model_redirects, group_ratios))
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
        "/v1/responses" | "/v1/responses/compact" | "/v1/codex/responses" => {
            DownstreamProtocol::Responses
        }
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

#[derive(Clone, Debug)]
pub(crate) struct RequestRoutingMeta {
    pub(crate) requested_service: urp::Service,
    pub(crate) model: String,
    pub(crate) max_multiplier: Option<Multiplier>,
    /// The identifier that the client gave the conversation.
    pub(crate) affinity_explicit: Option<String>,
    /// How the conversation begins.
    pub(crate) affinity_opening: Option<String>,
    pub(crate) responses_ws_policy: ResponsesWsRoutePolicy,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct TriedProvider {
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

const UPSTREAM_RESPONSE_MODEL_MAX_CHARS: usize = 200;

pub(crate) fn mismatched_upstream_response_model(sent: &str, observed: &str) -> Option<String> {
    let observed = observed.trim();
    if observed.is_empty() {
        return None;
    }
    let bounded: String = observed
        .chars()
        .take(UPSTREAM_RESPONSE_MODEL_MAX_CHARS)
        .collect();
    let sent = sent.trim();
    if !sent.is_empty() && sent.eq_ignore_ascii_case(&bounded) {
        return None;
    }
    Some(bounded)
}

/// The error code of a request whose client left.
pub const CLIENT_GONE: &str = "client_gone";
