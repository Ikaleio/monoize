use super::ServerHost;
use crate::users::{
    ApiKeyGroupRoutingMode, UserStore, resolve_effective_groups, resolve_user_permitted_groups,
};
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
        pinned_channel_id: None,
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
    let token = if let Some(auth_header) = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
    {
        Some(auth_header.strip_prefix("Bearer ").ok_or_else(|| {
            AppError::new(StatusCode::UNAUTHORIZED, "unauthorized", "invalid auth")
        })?)
    } else {
        headers
            .get("x-api-key")
            .and_then(|value| value.to_str().ok())
            .filter(|value| !value.is_empty())
            .or(gemini_key)
    };
    if let Some(auth) = authenticate_playground_session(headers, state, token.is_some()).await? {
        return Ok(auth);
    }
    let token = token
        .ok_or_else(|| AppError::new(StatusCode::UNAUTHORIZED, "unauthorized", "missing auth"))?;
    authenticate_token(token, &state.db.user_store)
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
    has_key: bool,
) -> AppResult<Option<AuthResult>> {
    let channel = headers.get("x-monoize-playground-channel");
    let forbidden = || {
        AppError::new(
            StatusCode::FORBIDDEN,
            "playground_channel_forbidden",
            "pinning a Channel requires an admin session",
        )
    };
    if has_key
        || !headers
            .get("x-monoize-internal-source")
            .is_some_and(|v| v == "playground")
    {
        return if channel.is_some() {
            Err(forbidden())
        } else {
            Ok(None)
        };
    }
    let db = &state.db;
    let user =
        crate::dashboard_handlers::session_helpers::session_user(headers, &db.user_store).await?;
    let pinned_channel_id = if let Some(channel) = channel {
        if !user.role.can_manage_users() {
            return Err(forbidden());
        }
        if headers.contains_key("x-monoize-playground-group") {
            return Err(AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_playground_source",
                "choose either a Channel or a group",
            ));
        }
        let id = channel
            .to_str()
            .map(str::trim)
            .ok()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                AppError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_playground_channel",
                    "invalid Channel id",
                )
            })?;
        Some(id.to_owned())
    } else {
        None
    };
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
    let groups = db.user_store.routing_groups().await.map_err(|error| {
        AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", error)
    })?;
    let permitted = resolve_user_permitted_groups(&user, &groups, plan_group_ids.as_deref());
    let effective_groups = if pinned_channel_id.is_some() {
        // The admin chose the Channel, so its group need not be in the automatic list.
        permitted.into_iter().map(|group| group.id).collect()
    } else {
        playground_groups(headers, &permitted)?
    };
    if effective_groups.is_empty() && pinned_channel_id.is_none() {
        return Err(playground_group_forbidden(
            "no automatic group is available to you; choose a group",
        ));
    }

    Ok(Some(AuthResult {
        client_session_ids: Vec::new(),
        requested_model: None,
        tenant_id: user.id.clone(),
        user_id: Some(user.id),
        username: Some(user.username),
        internal_source: Some("playground"),
        pinned_channel_id,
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
    }))
}

fn playground_groups(
    headers: &HeaderMap,
    permitted: &[crate::users::Group],
) -> AppResult<Vec<String>> {
    let selected = headers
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
        .filter(|value| !value.is_empty());
    let mode = match selected {
        None => ApiKeyGroupRoutingMode::Auto,
        Some(PLAYGROUND_GROUP_LOWEST_PRICE) => ApiKeyGroupRoutingMode::LowestPrice,
        Some(id) if permitted.iter().any(|group| group.id == id) => return Ok(vec![id.to_owned()]),
        Some(_) => {
            return Err(playground_group_forbidden(
                "playground routing group is not selectable",
            ));
        }
    };
    Ok(resolve_effective_groups(mode, &[], permitted))
}
