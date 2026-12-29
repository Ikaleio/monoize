//! Shared forwarding routes and the order of middleware around each host's endpoints.
use super::Gateway;
use crate::client_ip::TrustedProxyConfig;
use axum::{
    Router,
    body::Body,
    extract::DefaultBodyLimit,
    http::{Request, StatusCode, header},
    response::IntoResponse,
    routing::{get, post},
};
use serde_json::json;
use std::sync::Arc;
use tower_http::cors::CorsLayer;
use tower_http::request_id::{
    MakeRequestUuid, PropagateRequestIdLayer, RequestId, SetRequestIdLayer,
};
use tower_http::trace::TraceLayer;

mod encoding;

async fn canonical_request_id_middleware(
    mut request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let canonical = request
        .headers()
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .and_then(|value| axum::http::HeaderValue::from_str(value).ok())
        .unwrap_or_else(|| {
            axum::http::HeaderValue::from_str(&uuid::Uuid::new_v4().to_string())
                .expect("UUID request id is a valid header value")
        });
    request.headers_mut().insert(
        axum::http::header::HeaderName::from_static("x-request-id"),
        canonical.clone(),
    );
    let path = request.uri().path();
    let path = path
        .strip_prefix("/api/")
        .unwrap_or_else(|| path.trim_start_matches('/'));
    let gateway_request = request.method() == axum::http::Method::POST
        && (path.starts_with("v1/") || path.starts_with("v1beta/"));
    request
        .extensions_mut()
        .insert(RequestId::new(canonical.clone()));
    let mut response = next.run(request).await;
    if gateway_request {
        response
            .headers_mut()
            .insert("x-oneapi-request-id", canonical);
    }
    response
}

/// Upstream account headers reach clients only while `mask_sensitive_info` is off.
async fn mask_account_headers_middleware(
    axum::extract::State(state): axum::extract::State<Gateway>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let mut response = next.run(request).await;
    let account: Vec<_> = response
        .headers()
        .keys()
        .filter(|name| crate::upstream::is_account_header(name.as_str()))
        .cloned()
        .collect();
    if !account.is_empty() && state.monoize_runtime.read().await.mask_sensitive_info {
        for name in account {
            response.headers_mut().remove(name);
        }
    }
    response
}

pub fn layers(app: Router, state: &Gateway, proxies: TrustedProxyConfig) -> Router {
    app.layer(axum::middleware::from_fn_with_state(
        state.clone(),
        mask_account_headers_middleware,
    ))
    .layer(axum::middleware::from_fn_with_state(
        proxies,
        crate::client_ip::canonical_client_ip_middleware,
    ))
    .layer(DefaultBodyLimit::disable())
    .layer(axum::middleware::from_fn_with_state(
        state.capture.is_some(),
        payload_middleware,
    ))
    .layer(axum::middleware::from_fn(
        crate::handlers::native_body_limit_middleware,
    ))
    .layer(PropagateRequestIdLayer::new(
        axum::http::header::HeaderName::from_static("x-request-id"),
    ))
    .layer(axum::middleware::from_fn(canonical_request_id_middleware))
    .layer(SetRequestIdLayer::new(
        axum::http::header::HeaderName::from_static("x-request-id"),
        MakeRequestUuid,
    ))
    .layer(TraceLayer::new_for_http())
}

pub fn routes() -> Router<Gateway> {
    Router::new()
        .route(
            "/v1/urp",
            get(crate::handlers::urp_endpoint::upgrade).post(crate::handlers::urp_endpoint::http),
        )
        .route("/v1/models", get(crate::handlers::list_models))
        .route(
            "/v1/models/{*model}",
            get(crate::handlers::list_models).post(crate::handlers::gemini::post_model),
        )
        .route("/v1beta/models", get(crate::handlers::gemini::get_models))
        .route(
            "/v1beta/models/{*model}",
            get(crate::handlers::gemini::get_models).post(crate::handlers::gemini::post_model),
        )
        .route(
            "/v1/responses",
            get(crate::handlers::responses_websocket).post(crate::handlers::create_response),
        )
        .route(
            "/v1/responses/compact",
            post(crate::handlers::create_response),
        )
        .route(
            "/v1/codex/responses",
            get(crate::handlers::responses_websocket).post(crate::handlers::create_response),
        )
        .route(
            "/v1/chat/completions",
            post(crate::handlers::create_chat_completions),
        )
        .route("/v1/embeddings", post(crate::handlers::create_embeddings))
        .route("/v1/systemone", post(crate::handlers::create_system_one))
        .route("/v1/decisions", post(crate::handlers::create_decisions))
        .route(
            "/v1beta/decisions",
            post(crate::handlers::create_gemini_decisions),
        )
        .route("/v1/messages", post(crate::handlers::create_messages))
        .route(
            "/v1/messages/count_tokens",
            post(crate::handlers::count_messages_tokens),
        )
        .route(
            "/v1/images/generations",
            post(crate::handlers::image_api::create_image_generation),
        )
        .route(
            "/v1/images/edits",
            post(crate::handlers::image_api::create_image_edit),
        )
        .layer(CorsLayer::very_permissive())
        .route("/health", get(health_check))
}

async fn health_check() -> impl IntoResponse {
    (StatusCode::OK, axum::Json(json!({"status": "ok"})))
}

async fn payload_middleware(
    axum::extract::State(capture_enabled): axum::extract::State<bool>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let large = crate::payload::large_route(request.method(), request.uri().path());
    let limit = crate::payload::http_limit(large);
    let length = request
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|length| length.to_str().ok())
        .and_then(|length| length.parse::<u64>().ok());
    if length.is_some_and(|length| length > limit as u64) {
        return (
            axum::http::StatusCode::PAYLOAD_TOO_LARGE,
            "request body exceeds the configured size limit",
        )
            .into_response();
    }
    let (mut parts, body) = request.into_parts();
    let mut limited = Body::new(http_body_util::Limited::new(body, limit));
    let mut length = length;
    if parts.method == axum::http::Method::POST
        && parts.headers.contains_key(header::CONTENT_ENCODING)
    {
        let codec = match encoding::Codec::parse(&parts.headers) {
            Ok(codec) => codec,
            Err(status) => return (status, "unsupported content encoding").into_response(),
        };
        if let Some(codec) = codec {
            let Some(decoded) = codec.decode(limited) else {
                return (
                    StatusCode::SERVICE_UNAVAILABLE,
                    [(header::RETRY_AFTER, "1")],
                    "request decoder capacity exhausted",
                )
                    .into_response();
            };
            parts.headers.remove(header::CONTENT_ENCODING);
            parts.headers.remove(header::CONTENT_LENGTH);
            length = None;
            limited = Body::new(http_body_util::Limited::new(decoded, limit));
        }
    }
    let forward = next.run(Request::from_parts(parts, limited));
    if large {
        let bytes = length.map_or(crate::resources::MIB, |len| len as usize);
        let Some(_turn) = crate::resources::memory::admit_turn("http", bytes) else {
            return (
                axum::http::StatusCode::SERVICE_UNAVAILABLE,
                [(header::RETRY_AFTER, "1")],
                "node memory budget exhausted",
            )
                .into_response();
        };
        let watched = crate::capture::watching(capture_enabled, forward);
        let (response, capture) = crate::payload::scoped(Arc::default(), watched).await;
        match capture {
            Some(capture) => capture.answer(response),
            None => response,
        }
    } else {
        forward.await
    }
}
