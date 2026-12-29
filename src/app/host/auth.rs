use super::ServerHost;
use crate::users::{UserStore, resolve_effective_groups, resolve_user_permitted_groups};
use axum::http::{HeaderMap, StatusCode};
use monoize_core::auth::AuthResult;
use monoize_core::error::{AppError, AppResult};

/// Authenticate a token using database API keys.
///
/// For database API keys, the user_id is used as the tenant_id for isolation.
async fn authenticate_token(token: &str, store: &UserStore) -> Option<AuthResult> {
    if !token.starts_with("sk-") || token.len() < 12 {
        return None;
    }
    let (api_key, user) = match store.validate_api_key(token).await {
        Ok(candidate) => candidate?,
        Err(e) => {
            tracing::error!(error = %e, "API key validation failed due to internal error");
            return None;
        }
    };
    if monoize_core::runtime_settings::current().node_role == "replica" {
        store.wait_for_prior_charges(&user.id).await;
    }
    let plan_access = match store.get_active_billing_plan_access(&user.id).await {
        Ok(access) => access,
        Err(error) => {
            tracing::error!(user_id = %user.id, error = %error, "API key subscription lookup failed");
            return None;
        }
    };
    let groups = match store.routing_groups().await {
        Ok(groups) => groups,
        Err(error) => {
            tracing::error!(user_id = %user.id, error = %error, "API key group registry lookup failed");
            return None;
        }
    };
    let (plan_group_ids, plan_model_limits) = match plan_access {
        Some((g, m)) => (Some(g), m),
        None => (None, Vec::new()),
    };
    let permitted_groups = resolve_user_permitted_groups(&user, &groups, plan_group_ids.as_deref());
    let effective_groups = Some(resolve_effective_groups(
        api_key.group_routing_mode,
        &api_key.group_ids,
        &permitted_groups,
    ));
    Some(AuthResult {
        client_session_ids: Vec::new(),
        requested_model: None,
        tenant_id: user.id.clone(),
        user_id: Some(user.id),
        username: Some(user.username),
        api_key_id: Some(api_key.id),
        api_key_name: Some(api_key.name),
        internal_source: None,
        max_multiplier: api_key.max_multiplier,
        transforms: api_key.transforms,
        media_policy: api_key.media_policy,
        downstream_wire: api_key.downstream_wire,
        model_redirects: api_key.compiled_model_redirects,
        effective_groups,
        model_limits: api_key.model_limits,
        plan_model_limits,
        ip_whitelist: api_key.ip_whitelist,
        sub_account_enabled: api_key.sub_account_enabled,
        reasoning_envelope_enabled: api_key.reasoning_envelope_enabled,
        portable_reasoning: false,
        request_capture_mode: api_key.request_capture_mode,
        request_capture_retention: api_key.request_capture_retention,
        responses_ws_mode: api_key.responses_ws_mode,
        passthrough_api_key: None,
    })
}

pub(super) async fn authenticate(
    headers: &HeaderMap,
    state: &ServerHost,
    gemini_key: Option<&str>,
) -> AppResult<AuthResult> {
    let db = &state.db;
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

    authenticate_token(token, &db.user_store)
        .await
        .ok_or_else(|| AppError::new(StatusCode::UNAUTHORIZED, "unauthorized", "invalid token"))
}

const PLAYGROUND_GROUP_LOWEST_PRICE: &str = "__lowest_price__";

fn playground_group_forbidden(message: &'static str) -> AppError {
    AppError::new(StatusCode::FORBIDDEN, "playground_group_forbidden", message)
}

async fn authenticate_playground_session(
    headers: &HeaderMap,
    state: &ServerHost,
) -> AppResult<AuthResult> {
    let db = &state.db;
    let user =
        crate::dashboard_handlers::session_helpers::session_user(headers, &db.user_store).await?;
    let selected_group = headers
        .get("x-monoize-playground-group")
        .map(|value| value.to_str())
        .transpose()
        .map_err(|_| {
            AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_playground_group",
                "playground group header is not valid text",
            )
        })?
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);

    let groups = db.user_store.routing_groups().await.map_err(|error| {
        AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", error)
    })?;
    let plan_access = db
        .user_store
        .get_active_billing_plan_access(&user.id)
        .await
        .map_err(|error| {
            AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", error)
        })?;
    let (plan_group_ids, plan_model_limits) = match plan_access {
        Some((g, m)) => (Some(g), m),
        None => (None, Vec::new()),
    };
    let permitted =
        crate::users::resolve_user_permitted_groups(&user, &groups, plan_group_ids.as_deref());

    let effective_groups = match selected_group.as_deref() {
        None => {
            let ids: Vec<String> = permitted.into_iter().map(|g| g.id).collect();
            if ids.is_empty() {
                return Err(playground_group_forbidden(
                    "playground routing group is unavailable",
                ));
            }
            ids
        }
        Some(PLAYGROUND_GROUP_LOWEST_PRICE) => {
            let ids: Vec<String> = crate::users::sort_groups_lowest_price(&permitted)
                .into_iter()
                .map(|g| g.id)
                .collect();
            if ids.is_empty() {
                return Err(playground_group_forbidden(
                    "playground routing group is unavailable",
                ));
            }
            ids
        }
        Some(selected) => {
            if !permitted.iter().any(|group| group.id == selected) {
                return Err(playground_group_forbidden(
                    "playground routing group is not selectable",
                ));
            }
            vec![selected.to_string()]
        }
    };

    Ok(AuthResult {
        client_session_ids: Vec::new(),
        requested_model: None,
        tenant_id: user.id.clone(),
        user_id: Some(user.id),
        username: Some(user.username),
        internal_source: Some("playground"),
        api_key_id: None,
        api_key_name: None,
        max_multiplier: None,
        transforms: Vec::new(),
        media_policy: Default::default(),
        downstream_wire: Default::default(),
        model_redirects: Vec::new(),
        effective_groups: Some(effective_groups),
        model_limits: Vec::new(),
        plan_model_limits,
        ip_whitelist: Vec::new(),
        sub_account_enabled: false,
        reasoning_envelope_enabled: true,
        portable_reasoning: false,
        request_capture_mode: monoize_core::capture::RequestCaptureMode::Off,
        request_capture_retention: monoize_core::capture::RequestCaptureRetention::default(),
        responses_ws_mode: monoize_core::monoize_routing::ResponsesWsMode::Auto,
        passthrough_api_key: None,
    })
}
