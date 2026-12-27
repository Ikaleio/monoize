use super::*;
use axum::http::StatusCode;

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
    axum::extract::State(state): axum::extract::State<AppState>,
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

/// D1: replica nodes answer every non-API path with this error instead of mounting
/// the dashboard or the SPA.
async fn replica_disabled_fallback() -> axum::response::Response {
    (
        axum::http::StatusCode::NOT_FOUND,
        axum::Json(json!({
            "error": {
                "code": "replica_dashboard_disabled",
                "message": "dashboard and frontend are served by the primary node"
            }
        })),
    )
        .into_response()
}

async fn lite_ingress_middleware(
    axum::extract::State(lite): axum::extract::State<Arc<dyn crate::auth::LiteGateway>>,
    mut request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    if let Err(response) = lite.check_ingress(&mut request) {
        return *response;
    }
    next.run(request).await
}

async fn lite_fallback(
    axum::extract::State(state): axum::extract::State<AppState>,
) -> axum::response::Response {
    if state.lite.as_ref().is_some_and(|l| l.stealth_fallback()) {
        return StatusCode::NOT_FOUND.into_response();
    }
    (
        StatusCode::NOT_FOUND,
        axum::Json(json!({"error": {"code": "not_found", "message": "not found"}})),
    )
        .into_response()
}

pub fn build_app(state: AppState) -> Router {
    let root_api_router = build_root_api_router(&state);
    let csp = ContentSecurityPolicy::new(state.cap_verifier.api_origin());
    let app = if state.is_lite() {
        root_api_router
    } else if state.node.is_replica() {
        // D1/D2: API-only surface; /v1/** and /metrics stay local.
        root_api_router.fallback(replica_disabled_fallback)
    } else {
        let api_router = root_api_router.clone().merge(build_dashboard_api_router());
        let mut app = root_api_router.nest("/api", api_router);
        if state.metering_token_digest.is_some() {
            // PRP6/I1: ingest mounted only when a replica token is configured.
            app = app.route(
                crate::replica::metering::METERING_INGEST_PATH,
                post(crate::replica::metering::ingest_metering_handler),
            );
        }
        app.fallback(crate::frontend::frontend_fallback)
    };
    let app = app
        .merge(build_balance_compatibility_router())
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            mask_account_headers_middleware,
        ))
        .layer(axum::middleware::from_fn_with_state(
            state.trusted_proxies.clone(),
            crate::client_ip::canonical_client_ip_middleware,
        ))
        .layer(DefaultBodyLimit::disable())
        .layer(axum::middleware::from_fn(payload_middleware))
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
        .layer(TraceLayer::new_for_http());
    if let Some(lite) = state.lite.as_ref() {
        let lite = Arc::clone(lite);
        // Router::layer runs after path matching. Strip a Lite path prefix before
        // dispatch and keep stealth misses outside request-id and frontend CSP headers.
        let gateway = app.fallback(lite_fallback).with_state(state);
        return Router::new()
            .fallback_service(gateway)
            .layer(axum::middleware::from_fn_with_state(
                lite,
                lite_ingress_middleware,
            ))
            .layer(axum::middleware::from_fn(
                crate::handlers::gemini::remove_query_key,
            ));
    }
    app.with_state(state)
        .layer(axum::middleware::from_fn(
            crate::handlers::gemini::remove_query_key,
        ))
        // Security headers
        .layer(SetResponseHeaderLayer::overriding(
            axum::http::header::HeaderName::from_static("x-content-type-options"),
            axum::http::HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            axum::http::header::HeaderName::from_static("x-frame-options"),
            axum::http::HeaderValue::from_static("DENY"),
        ))
        .layer(axum::middleware::from_fn_with_state(
            csp,
            content_security_policy_middleware,
        ))
}

#[derive(Clone)]
struct ContentSecurityPolicy {
    connect_src: String,
}

impl ContentSecurityPolicy {
    fn new(cap_origin: Option<String>) -> Self {
        let connect_src = match cap_origin {
            Some(origin) => format!("'self' {origin}"),
            None => "'self'".to_string(),
        };
        Self { connect_src }
    }
}

#[derive(Clone)]
#[allow(dead_code)]
pub(crate) struct CspNonce(pub String);

async fn content_security_policy_middleware(
    axum::extract::State(config): axum::extract::State<ContentSecurityPolicy>,
    mut request: Request<Body>,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    request.extensions_mut().insert(CspNonce(nonce.clone()));
    let mut response = next.run(request).await;
    let policy = format!(
        "default-src 'self'; script-src 'self' 'wasm-unsafe-eval' 'nonce-{nonce}'; style-src 'self' 'unsafe-inline' https://fonts.googleapis.com https://fontsapi.zeoseven.com; img-src * data:; connect-src {}; font-src 'self' https://fonts.gstatic.com https://fontsapi.zeoseven.com; worker-src 'self' blob:; frame-ancestors 'none'",
        config.connect_src
    );
    if let Ok(value) = header::HeaderValue::from_str(&policy) {
        response
            .headers_mut()
            .insert(header::CONTENT_SECURITY_POLICY, value);
    }
    response
}

fn build_v1_router() -> Router<AppState> {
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
}

async fn health_check() -> impl IntoResponse {
    (StatusCode::OK, axum::Json(json!({"status": "ok"})))
}

fn build_root_api_router(state: &AppState) -> Router<AppState> {
    let router = build_v1_router().route("/health", get(health_check));
    let metrics_path = &state.runtime.metrics_path;
    if state.is_lite() {
        return router.route(metrics_path, get(crate::handlers::metrics));
    }
    router
        .route(metrics_path, get(crate::dashboard_handlers::get_metrics))
        .route(
            "/presets/providers",
            get(crate::dashboard_handlers::get_provider_presets),
        )
        .route(
            "/presets/apikeys",
            get(crate::dashboard_handlers::get_apikey_presets),
        )
}

fn build_balance_compatibility_router() -> Router<AppState> {
    Router::new()
        .route("/api/codex/usage", get(crate::handlers::codex_usage))
        .route("/user/balance", get(crate::handlers::deepseek_user_balance))
        .layer(CorsLayer::very_permissive())
}

fn build_dashboard_api_router() -> Router<AppState> {
    use crate::dashboard_handlers::passkeys;

    Router::new()
        .route(
            "/dashboard/auth/register",
            post(crate::dashboard_handlers::register),
        )
        .route(
            "/dashboard/auth/login",
            post(crate::dashboard_handlers::login),
        )
        .route(
            "/dashboard/auth/login/2fa",
            post(crate::dashboard_handlers::two_factor::login),
        )
        .route("/dashboard/auth/passkeys", get(passkeys::list))
        .route(
            "/dashboard/auth/passkeys/register/start",
            post(passkeys::start_registration),
        )
        .route(
            "/dashboard/auth/passkeys/register/finish",
            post(passkeys::finish_registration),
        )
        .route(
            "/dashboard/auth/passkeys/login/start",
            post(passkeys::start_login),
        )
        .route(
            "/dashboard/auth/passkeys/login/finish",
            post(passkeys::finish_login),
        )
        .route(
            "/dashboard/auth/passkeys/{id}",
            put(passkeys::rename).delete(passkeys::delete),
        )
        .route(
            "/dashboard/auth/2fa/setup",
            post(crate::dashboard_handlers::two_factor::setup),
        )
        .route(
            "/dashboard/auth/2fa",
            post(crate::dashboard_handlers::two_factor::manage),
        )
        .route(
            "/dashboard/captcha/challenge",
            post(crate::dashboard_handlers::create_captcha_challenge),
        )
        .route(
            "/dashboard/captcha/redeem",
            post(crate::dashboard_handlers::redeem_captcha_challenge),
        )
        .route(
            "/dashboard/auth/logout",
            post(crate::dashboard_handlers::logout),
        )
        .route("/dashboard/auth/me", get(crate::dashboard_handlers::get_me))
        .route(
            "/dashboard/auth/me",
            put(crate::dashboard_handlers::update_me),
        )
        .route(
            "/dashboard/auth/password",
            put(crate::dashboard_handlers::change_password),
        )
        .route(
            "/dashboard/users",
            get(crate::dashboard_handlers::list_users),
        )
        .route(
            "/dashboard/users",
            post(crate::dashboard_handlers::create_user),
        )
        .route(
            "/dashboard/users/{user_id}",
            get(crate::dashboard_handlers::get_user),
        )
        .route(
            "/dashboard/users/{user_id}",
            put(crate::dashboard_handlers::update_user),
        )
        .route(
            "/dashboard/users/{user_id}",
            axum::routing::delete(crate::dashboard_handlers::delete_user),
        )
        .route(
            "/dashboard/users/{user_id}/api-keys",
            get(crate::dashboard_handlers::list_user_api_keys_admin),
        )
        .merge(dashboard_account_routes())
        .merge(dashboard_routing_routes())
        .merge(dashboard_model_routes())
        .merge(dashboard_usage_routes())
}

fn dashboard_account_routes() -> Router<AppState> {
    Router::new()
        .route(
            "/dashboard/admin/announcements",
            get(crate::dashboard_handlers::announcements::manage)
                .post(crate::dashboard_handlers::announcements::create),
        )
        .route(
            "/dashboard/admin/announcements/{id}",
            put(crate::dashboard_handlers::announcements::update)
                .delete(crate::dashboard_handlers::announcements::delete),
        )
        .route(
            "/dashboard/announcements",
            get(crate::dashboard_handlers::announcements::pending),
        )
        .route(
            "/dashboard/announcements/history",
            get(crate::dashboard_handlers::announcements::history),
        )
        .route(
            "/dashboard/announcements/stream",
            get(crate::dashboard_handlers::announcements::stream),
        )
        .route(
            "/dashboard/announcements/{id}/ack",
            post(crate::dashboard_handlers::announcements::acknowledge),
        )
        .route(
            "/dashboard/users/{user_id}/billing-plan-subscription",
            get(crate::dashboard_handlers::get_user_billing_plan_subscription)
                .put(crate::dashboard_handlers::assign_user_billing_plan_subscription)
                .delete(crate::dashboard_handlers::revoke_user_billing_plan_subscription),
        )
        .route(
            "/dashboard/billing-plans",
            get(crate::dashboard_handlers::list_billing_plans)
                .post(crate::dashboard_handlers::create_billing_plan),
        )
        .route(
            "/dashboard/billing-plans/marketplace",
            get(crate::dashboard_handlers::list_billing_plan_marketplace),
        )
        .route(
            "/dashboard/billing-plan-subscription",
            get(crate::dashboard_handlers::get_billing_plan_subscription),
        )
        .route(
            "/dashboard/billing-plans/{plan_id}",
            put(crate::dashboard_handlers::update_billing_plan)
                .delete(crate::dashboard_handlers::delete_billing_plan),
        )
        .route(
            "/dashboard/billing-plans/{plan_id}/purchase",
            post(crate::dashboard_handlers::purchase_billing_plan),
        )
        .route(
            "/dashboard/tokens",
            get(crate::dashboard_handlers::list_my_api_keys),
        )
        .route(
            "/dashboard/tokens",
            post(crate::dashboard_handlers::create_api_key),
        )
        .route(
            "/dashboard/tokens/batch-delete",
            post(crate::dashboard_handlers::batch_delete_api_keys),
        )
        .route(
            "/dashboard/tokens/{key_id}",
            get(crate::dashboard_handlers::get_api_key),
        )
        .route(
            "/dashboard/tokens/{key_id}",
            put(crate::dashboard_handlers::update_api_key),
        )
        .route(
            "/dashboard/tokens/{key_id}",
            axum::routing::delete(crate::dashboard_handlers::delete_api_key),
        )
        .route(
            "/dashboard/tokens/{key_id}/transfer",
            post(crate::dashboard_handlers::transfer_to_sub_account),
        )
        .route(
            "/dashboard/settings/runtime",
            get(crate::runtime_settings::get).put(crate::runtime_settings::update),
        )
        .route(
            "/dashboard/settings",
            get(crate::dashboard_handlers::get_settings),
        )
        .route(
            "/dashboard/settings",
            put(crate::dashboard_handlers::update_settings),
        )
        .route(
            "/dashboard/settings/public",
            get(crate::dashboard_handlers::get_public_settings),
        )
}

fn dashboard_routing_routes() -> Router<AppState> {
    Router::new()
        .route(
            "/dashboard/stats",
            get(crate::dashboard_handlers::get_dashboard_stats),
        )
        .route(
            "/dashboard/config",
            get(crate::dashboard_handlers::get_config_overview),
        )
        .route(
            "/dashboard/groups",
            get(crate::dashboard_handlers::list_dashboard_groups),
        )
        .route(
            "/dashboard/groups",
            post(crate::dashboard_handlers::create_group),
        )
        .route(
            "/dashboard/groups/reorder",
            post(crate::dashboard_handlers::reorder_groups),
        )
        .route(
            "/dashboard/groups/{group_id}",
            put(crate::dashboard_handlers::update_group),
        )
        .route(
            "/dashboard/groups/{group_id}",
            axum::routing::delete(crate::dashboard_handlers::delete_group),
        )
        .route(
            "/dashboard/providers",
            get(crate::dashboard_handlers::list_providers),
        )
        .route(
            "/dashboard/providers",
            post(crate::dashboard_handlers::create_provider),
        )
        .route(
            "/dashboard/providers/reorder",
            post(crate::dashboard_handlers::reorder_providers),
        )
        .route(
            "/dashboard/providers/{provider_id}",
            get(crate::dashboard_handlers::get_provider),
        )
        .route(
            "/dashboard/providers/{provider_id}",
            put(crate::dashboard_handlers::update_provider),
        )
        .route(
            "/dashboard/providers/{provider_id}",
            axum::routing::delete(crate::dashboard_handlers::delete_provider),
        )
        .route(
            "/dashboard/transforms/registry",
            get(crate::dashboard_handlers::get_transform_registry),
        )
        .route(
            "/dashboard/custom-transforms",
            get(crate::dashboard_handlers::list_custom_transforms)
                .post(crate::dashboard_handlers::create_custom_transform),
        )
        .route(
            "/dashboard/custom-transforms/references",
            get(crate::dashboard_handlers::list_custom_transform_references),
        )
        .route(
            "/dashboard/custom-transforms/{id}",
            put(crate::dashboard_handlers::update_custom_transform)
                .delete(crate::dashboard_handlers::delete_custom_transform),
        )
        .route(
            "/dashboard/model-capabilities/rules",
            get(crate::dashboard_handlers::list_capability_rules),
        )
        .route(
            "/dashboard/model-capabilities/rules/{id}",
            put(crate::dashboard_handlers::upsert_capability_rule)
                .delete(crate::dashboard_handlers::delete_capability_rule),
        )
        .route(
            "/dashboard/model-capabilities/aliases",
            get(crate::dashboard_handlers::list_model_aliases),
        )
        .route(
            "/dashboard/model-capabilities/aliases/{id}",
            put(crate::dashboard_handlers::upsert_model_alias)
                .delete(crate::dashboard_handlers::delete_model_alias),
        )
        .route(
            "/dashboard/model-capabilities/resolve",
            post(crate::dashboard_handlers::resolve_model_capabilities),
        )
}

fn dashboard_model_routes() -> Router<AppState> {
    Router::new()
        // Model metadata and marketplace
        .route(
            "/dashboard/model-metadata",
            get(crate::dashboard_handlers::list_model_metadata),
        )
        .route(
            "/dashboard/marketplace/models",
            get(crate::dashboard_handlers::list_marketplace_models),
        )
        .route(
            "/dashboard/model-metadata/sync/models-dev",
            post(crate::dashboard_handlers::sync_model_metadata_models_dev),
        )
        .route(
            "/dashboard/model-metadata/{*model_id}",
            get(crate::dashboard_handlers::get_model_metadata)
                .put(crate::dashboard_handlers::upsert_model_metadata)
                .delete(crate::dashboard_handlers::delete_model_metadata),
        )
        .route(
            "/dashboard/model-prices",
            get(crate::dashboard_handlers::list_model_prices),
        )
        .route(
            "/dashboard/price-estimate",
            post(crate::dashboard_handlers::estimate_model_price),
        )
        .route(
            "/dashboard/model-prices/unpriced",
            get(crate::dashboard_handlers::list_unpriced_models),
        )
        .route(
            "/dashboard/price-sync/runs",
            get(crate::dashboard_handlers::list_price_sync_runs),
        )
        .route(
            "/dashboard/price-sync/{source}/preview",
            post(crate::dashboard_handlers::preview_price_sync),
        )
        .route(
            "/dashboard/price-sync/{source}/apply",
            post(crate::dashboard_handlers::apply_price_sync),
        )
        .route(
            "/dashboard/model-prices/{*model_id}",
            put(crate::dashboard_handlers::save_model_price)
                .delete(crate::dashboard_handlers::delete_model_price),
        )
        .route(
            "/dashboard/providers/{provider_id}/channels/{channel_id}/test",
            post(crate::dashboard_handlers::test_channel),
        )
        .route(
            "/dashboard/providers/{provider_id}/channels/{channel_id}/enabled",
            put(crate::dashboard_handlers::set_channel_enabled),
        )
        .route(
            "/dashboard/fetch-channel-models",
            post(crate::dashboard_handlers::fetch_channel_models),
        )
        .route(
            "/dashboard/probe-channel-websocket",
            post(crate::dashboard_handlers::probe_channel_websocket),
        )
}

fn dashboard_usage_routes() -> Router<AppState> {
    Router::new()
        .route(
            "/dashboard/request-logs/stream",
            get(crate::dashboard_handlers::stream_request_logs),
        )
        .route(
            "/dashboard/request-logs",
            get(crate::dashboard_handlers::list_my_request_logs),
        )
        .route(
            "/dashboard/request-captures/{request_id}",
            get(crate::dashboard_handlers::get_request_capture),
        )
        .route(
            "/dashboard/request-captures/{request_id}/text",
            get(crate::dashboard_handlers::get_request_capture_text),
        )
        .route(
            "/dashboard/request-captures/{request_id}/download",
            get(crate::dashboard_handlers::download_request_capture),
        )
        .route(
            "/dashboard/request-captures/{request_id}/pin",
            put(crate::dashboard_handlers::pin_request_capture),
        )
        .route(
            "/dashboard/analytics",
            get(crate::dashboard_handlers::get_dashboard_analytics),
        )
        .route(
            "/dashboard/me/usage",
            get(crate::dashboard_handlers::home::summary),
        )
        .route(
            "/dashboard/me/usage/requests",
            get(crate::dashboard_handlers::home::requests),
        )
        .route(
            "/dashboard/me/usage/recent",
            get(crate::dashboard_handlers::home::recent),
        )
        .route(
            "/dashboard/performance",
            get(crate::dashboard_handlers::get_dashboard_performance),
        )
        .route(
            "/dashboard/me/live-usage",
            get(crate::dashboard_handlers::get_my_live_usage),
        )
        .route(
            "/dashboard/admin/overview",
            get(crate::dashboard_handlers::get_admin_overview),
        )
        .route(
            "/dashboard/recharge/channels",
            get(crate::recharge::handlers::list_recharge_channels),
        )
        .route(
            "/dashboard/recharge/orders",
            get(crate::recharge::handlers::list_recharge_orders)
                .post(crate::recharge::handlers::create_recharge_order),
        )
        .route(
            "/dashboard/recharge/orders/{order_id}",
            get(crate::recharge::handlers::get_recharge_order),
        )
        .route(
            "/dashboard/recharge/orders/{order_id}/refund",
            post(crate::recharge::handlers::refund_recharge_order),
        )
        .route(
            "/dashboard/ledger",
            get(crate::recharge::handlers::list_ledger),
        )
        .route(
            "/dashboard/payment-channels",
            get(crate::recharge::handlers::list_payment_channels)
                .post(crate::recharge::handlers::create_payment_channel),
        )
        .route(
            "/dashboard/payment-channels/{channel_id}",
            put(crate::recharge::handlers::update_payment_channel)
                .delete(crate::recharge::handlers::delete_payment_channel),
        )
        // RC-N1: outside session auth; adapter signatures are the only
        // authenticity source. Mounted here so replicas never expose it.
        .route(
            "/pay/notify/{payment_channel_id}",
            get(crate::recharge::handlers::pay_notify).post(crate::recharge::handlers::pay_notify),
        )
}

async fn payload_middleware(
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
    let (parts, body) = request.into_parts();
    let limited = Body::new(http_body_util::Limited::new(body, limit));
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
        let watched = crate::request_capture::watching(forward);
        let (response, capture) = crate::payload::scoped(Arc::default(), watched).await;
        match capture {
            Some(capture) => capture.answer(response),
            None => response,
        }
    } else {
        forward.await
    }
}
