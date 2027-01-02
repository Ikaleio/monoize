use super::*;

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

pub fn build_app(state: AppState) -> Router {
    let root_api_router = build_root_api_router(&state);
    let csp = ContentSecurityPolicy::new(state.cap_verifier.api_origin());
    let app = if state.node.is_replica() {
        // D1/D2: API-only surface; /v1/** and /metrics stay local.
        root_api_router.fallback(replica_disabled_fallback)
    } else {
        let api_router = root_api_router
            .clone()
            .merge(build_dashboard_api_router(&state));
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
    let app = monoize_core::gateway::router::layers(
        app.merge(build_balance_compatibility_router())
            .with_state(state.clone()),
        &state.gateway,
        state.trusted_proxies.clone(),
    );
    app.layer(axum::middleware::from_fn(
        monoize_core::handlers::gemini::remove_query_key,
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
    .layer(axum::middleware::from_fn(
        session_token_from_query_middleware,
    ))
}

/// Reverse proxies that strip client Cookie/Authorization headers can still
/// forward the dashboard session token via a query parameter.
async fn session_token_from_query_middleware(
    mut request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    // A reverse proxy may inject its own Authorization header; an explicit
    // dashboard session token in the query must take precedence over it.
    if let Some(token) = request
            .uri()
            .query()
            .and_then(|query| {
                query
                    .split('&')
                    .find_map(|pair| pair.strip_prefix("_session_token="))
            })
            .filter(|token| {
                !token.is_empty()
                    && token.len() <= 128
                    && token
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            })
        && let Ok(value) = axum::http::HeaderValue::from_str(&format!("Bearer {token}"))
    {
        request
            .headers_mut()
            .insert(axum::http::header::AUTHORIZATION, value);
    }
    next.run(request).await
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

fn build_root_api_router(state: &AppState) -> Router<AppState> {
    let router = monoize_core::gateway::router::routes().with_state(state.gateway.clone());
    let metrics_path = &state.runtime.metrics_path;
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
        .route("/api/codex/usage", get(super::account_balance::codex_usage))
        .route(
            "/user/balance",
            get(super::account_balance::deepseek_user_balance),
        )
        .layer(CorsLayer::very_permissive())
}

fn build_dashboard_api_router(state: &AppState) -> Router<AppState> {
    use crate::dashboard_handlers::{access_tokens, passkeys, session_helpers};

    Router::new()
        .route(
            "/dashboard/access-tokens",
            get(access_tokens::list).post(access_tokens::create),
        )
        .route(
            "/dashboard/access-tokens/{id}",
            axum::routing::delete(access_tokens::revoke),
        )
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
        .route(
            "/dashboard/auth/oauth/providers",
            get(crate::dashboard_handlers::oauth::public_providers),
        )
        .route(
            "/dashboard/auth/oauth/{provider}/public",
            get(crate::dashboard_handlers::oauth::public_config),
        )
        .route(
            "/dashboard/auth/oauth/{provider}/config",
            get(crate::dashboard_handlers::oauth::admin_config)
                .put(crate::dashboard_handlers::oauth::update_admin_config),
        )
        .route(
            "/dashboard/auth/oauth/{provider}/start",
            get(crate::dashboard_handlers::oauth::start),
        )
        .route(
            "/dashboard/auth/oauth/{provider}/callback",
            get(crate::dashboard_handlers::oauth::callback),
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
            "/dashboard/users/{user_id}/balance-adjustments",
            post(crate::dashboard_handlers::adjust_balance),
        )
        .route(
            "/dashboard/users/{user_id}/api-keys",
            get(crate::dashboard_handlers::list_user_api_keys_admin)
                .post(crate::dashboard_handlers::create_user_api_key),
        )
        .route(
            "/dashboard/users/{user_id}/api-keys/{key_id}",
            put(crate::dashboard_handlers::update_user_api_key)
                .delete(crate::dashboard_handlers::delete_user_api_key),
        )
        .merge(dashboard_account_routes())
        .merge(crate::dashboard_handlers::codes::routes())
        .merge(crate::dashboard_handlers::email::routes())
        .merge(dashboard_routing_routes())
        .merge(dashboard_model_routes())
        .merge(dashboard_usage_routes())
        .layer(axum::middleware::from_fn_with_state(
            state.db.clone(),
            session_helpers::guard_token,
        ))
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
            get(crate::app::options::get).put(crate::app::options::update),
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
            "/dashboard/groups/auto",
            put(crate::dashboard_handlers::set_auto_groups),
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
            "/dashboard/playground/model-kinds",
            post(crate::dashboard_handlers::playground::model_kinds)
                .layer(tower_http::limit::RequestBodyLimitLayer::new(512 * 1024)),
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
            "/dashboard/providers/{provider_id}/channels",
            post(crate::dashboard_handlers::providers::channels::create),
        )
        .route(
            "/dashboard/providers/{provider_id}/channels/{channel_id}",
            axum::routing::patch(crate::dashboard_handlers::providers::channels::patch)
                .delete(crate::dashboard_handlers::providers::channels::delete),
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
