use super::extract::Json;
use crate::app::AppState;
use crate::dashboard_handlers::session_helpers::{
    TokenAccess, get_current_user, require_admin, require_manageable_user,
};
use crate::users::currency::{format_nano_to_usd, parse_nano_usd};
use crate::users::{ApiKey, BalanceMutationError, CreateApiKeyWithLimitError, User, UserStore};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
pub use monoize_core::api_keys::{
    ApiKeyCreatedResponse, ApiKeyResponse, BatchDeleteApiKeysRequest, CreateApiKeyRequest,
    UpdateApiKeyRequest,
};
use monoize_core::error::{AppError, AppResult};
use serde::Deserialize;
use serde_json::json;

pub(super) fn nano_balance_fields(nano_str: &str) -> Result<(String, String), String> {
    let nano = parse_nano_usd(nano_str)?;
    Ok((nano_str.to_string(), format_nano_to_usd(nano)))
}

fn api_key_created_response(k: ApiKey, key: String) -> Result<ApiKeyCreatedResponse, String> {
    let (nano, usd) = nano_balance_fields(&k.sub_account_balance_nano)?;
    Ok(ApiKeyCreatedResponse {
        id: k.id,
        name: k.name,
        key,
        key_prefix: k.key_prefix,
        created_at: crate::timestamps::rfc3339(k.created_at),
        expires_at: k.expires_at.map(crate::timestamps::rfc3339),
        sub_account_enabled: k.sub_account_enabled,
        sub_account_balance_nano_usd: nano,
        sub_account_balance_usd: usd,
        model_limits: k.model_limits,
        ip_whitelist: k.ip_whitelist,
        group_routing_mode: k.group_routing_mode,
        group_ids: k.group_ids,
        max_multiplier: k.max_multiplier,
        transforms: k.transforms,
        media_policy: k.media_policy,
        downstream_wire: k.downstream_wire,
        capability_overrides: k.capability_overrides,
        model_redirects: k.model_redirects,
        reasoning_envelope_enabled: k.reasoning_envelope_enabled,
        request_capture_mode: k.request_capture_mode,
        request_capture_retention: k.request_capture_retention,
        responses_ws_mode: k.responses_ws_mode,
    })
}

fn api_key_response(mut k: ApiKey, hide_key: bool) -> Result<ApiKeyResponse, String> {
    let last_used_at = k.last_used_at.map(crate::timestamps::rfc3339);
    let enabled = k.enabled;
    let key = if hide_key {
        String::new()
    } else {
        std::mem::take(&mut k.key)
    };
    Ok(ApiKeyResponse {
        key_data: api_key_created_response(k, key)?,
        last_used_at,
        enabled,
        key_env: None,
    })
}

fn internal_error(e: String) -> AppError {
    AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e)
}

pub async fn list_my_api_keys(
    State(state): State<AppState>,
    headers: HeaderMap,
    access: Option<axum::Extension<TokenAccess>>,
) -> AppResult<impl IntoResponse> {
    let user = get_current_user(&headers, &state).await?;
    let hide_key = TokenAccess::is_read_only(access);

    let keys = state
        .full_db()
        .user_store
        .list_user_api_keys(&user.id)
        .await
        .map_err(internal_error)?;
    let responses = keys
        .into_iter()
        .map(|key| api_key_response(key, hide_key))
        .collect::<Result<Vec<_>, String>>()
        .map_err(internal_error)?;

    Ok(Json(responses))
}

/// Admin read-only view of another user's keys (TM 2.1a). The full secret is never returned.
pub async fn list_user_api_keys_admin(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
) -> AppResult<impl IntoResponse> {
    manageable_owner(&state, &headers, &user_id).await?;
    let user_store = &state.full_db().user_store;
    let keys = user_store
        .list_user_api_keys(&user_id)
        .await
        .map_err(internal_error)?;
    let responses = keys
        .into_iter()
        .map(|key| api_key_response(key, true))
        .collect::<Result<Vec<_>, String>>()
        .map_err(internal_error)?;

    Ok(Json(responses))
}

pub async fn create_api_key(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<CreateApiKeyRequest>,
) -> AppResult<impl IntoResponse> {
    let user = get_current_user(&headers, &state).await?;
    let caller_is_admin = user.role.can_manage_system();
    create_for_owner(&state, user, input, caller_is_admin).await
}

async fn manageable_owner(
    state: &AppState,
    headers: &HeaderMap,
    user_id: &str,
) -> AppResult<(User, User)> {
    let admin = require_admin(headers, state).await?;
    let owner = require_manageable_user(state, &admin, user_id).await?;
    Ok((admin, owner))
}

pub async fn create_user_api_key(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
    Json(input): Json<CreateApiKeyRequest>,
) -> AppResult<impl IntoResponse> {
    let (admin, owner) = manageable_owner(&state, &headers, &user_id).await?;
    create_for_owner(&state, owner, input, admin.role.can_manage_system()).await
}

async fn create_for_owner(
    state: &AppState,
    user: User,
    input: CreateApiKeyRequest,
    caller_is_admin: bool,
) -> AppResult<(
    StatusCode,
    [(header::HeaderName, &'static str); 1],
    Json<ApiKeyCreatedResponse>,
)> {
    input.validate_expiry()?;

    let db = state.full_db();
    let user_store = &db.user_store;
    let settings_store = &db.settings_store;

    let max_per_user = settings_store
        .get_api_key_max_per_user()
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;

    let owner_is_admin = user.role.can_manage_system();

    let (api_key, key) = user_store
        .create_api_key_extended_with_limit(
            &user.id,
            input,
            caller_is_admin,
            owner_is_admin,
            max_per_user,
        )
        .await
        .map_err(|error| match error {
            CreateApiKeyWithLimitError::LimitReached { limit } => AppError::new(
                StatusCode::FORBIDDEN,
                "max_api_keys_reached",
                format!("maximum of {limit} API keys allowed per user"),
            ),
            CreateApiKeyWithLimitError::InvalidRequest(error) => {
                AppError::new(StatusCode::BAD_REQUEST, "invalid_request", error)
            }
        })?;

    let response = api_key_created_response(api_key, key).map_err(internal_error)?;
    Ok((
        StatusCode::CREATED,
        [(header::CACHE_CONTROL, "no-store")],
        Json(response),
    ))
}

async fn require_owned_api_key(
    user_store: &UserStore,
    owner: &User,
    key_id: &str,
) -> AppResult<ApiKey> {
    user_store
        .get_api_key_for_user(key_id, &owner.id)
        .await
        .map_err(internal_error)?
        .ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "not_found", "API key not found"))
}

pub async fn delete_api_key(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(key_id): Path<String>,
) -> AppResult<impl IntoResponse> {
    let user = get_current_user(&headers, &state).await?;
    delete_for_owner(&state.full_db().user_store, &user, &key_id).await
}

pub async fn delete_user_api_key(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((user_id, key_id)): Path<(String, String)>,
) -> AppResult<impl IntoResponse> {
    let (_, owner) = manageable_owner(&state, &headers, &user_id).await?;
    delete_for_owner(&state.full_db().user_store, &owner, &key_id).await
}

async fn delete_for_owner(
    store: &UserStore,
    owner: &User,
    key_id: &str,
) -> AppResult<Json<serde_json::Value>> {
    require_owned_api_key(store, owner, key_id).await?;
    store.delete_api_key(key_id).await.map_err(internal_error)?;
    Ok(Json(json!({ "success": true })))
}

pub async fn get_api_key(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(key_id): Path<String>,
    access: Option<axum::Extension<TokenAccess>>,
) -> AppResult<impl IntoResponse> {
    let user = get_current_user(&headers, &state).await?;
    let api_key = require_owned_api_key(&state.full_db().user_store, &user, &key_id).await?;
    Ok(Json(
        api_key_response(api_key, TokenAccess::is_read_only(access)).map_err(internal_error)?,
    ))
}

pub async fn update_api_key(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(key_id): Path<String>,
    Json(body): Json<UpdateApiKeyRequest>,
) -> AppResult<impl IntoResponse> {
    let user = get_current_user(&headers, &state).await?;
    let caller_is_admin = user.role.can_manage_system();
    update_for_owner(
        &state.full_db().user_store,
        &user,
        &key_id,
        body,
        caller_is_admin,
        false,
    )
    .await
}

pub async fn update_user_api_key(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((user_id, key_id)): Path<(String, String)>,
    Json(body): Json<UpdateApiKeyRequest>,
) -> AppResult<impl IntoResponse> {
    let (admin, owner) = manageable_owner(&state, &headers, &user_id).await?;
    update_for_owner(
        &state.full_db().user_store,
        &owner,
        &key_id,
        body,
        admin.role.can_manage_system(),
        true,
    )
    .await
}

async fn update_for_owner(
    user_store: &UserStore,
    owner: &User,
    key_id: &str,
    body: UpdateApiKeyRequest,
    caller_is_admin: bool,
    hide_key: bool,
) -> AppResult<Json<ApiKeyResponse>> {
    require_owned_api_key(user_store, owner, key_id).await?;
    let updated_key = user_store
        .update_api_key(
            key_id,
            body,
            caller_is_admin,
            owner.role.can_manage_system(),
        )
        .await
        .map_err(|e| match e {
            BalanceMutationError::BalanceChanged => AppError::new(
                StatusCode::CONFLICT,
                "balance_changed",
                "sub-account balance changed since it was read",
            )
            .with_param("sub_account_balance_nano_usd"),
            BalanceMutationError::Other(e) => {
                AppError::new(StatusCode::BAD_REQUEST, "invalid_request", e)
            }
        })?;

    Ok(Json(
        api_key_response(updated_key, hide_key).map_err(internal_error)?,
    ))
}

pub async fn batch_delete_api_keys(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<BatchDeleteApiKeysRequest>,
) -> AppResult<impl IntoResponse> {
    let user = get_current_user(&headers, &state).await?;

    body.validate()?;

    let user_store = &state.full_db().user_store;

    let ids_to_delete = user_store
        .filter_user_api_key_ids(&user.id, &body.ids)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;

    let deleted_count = user_store
        .batch_delete_api_keys(&ids_to_delete)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;

    Ok(Json(
        json!({ "success": true, "deleted_count": deleted_count }),
    ))
}

pub async fn get_apikey_presets(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    Ok(Json(crate::presets::apikey_presets()))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransferToSubAccountRequest {
    pub amount_nano_usd: Option<String>,
    pub amount_usd: Option<String>,
}

pub async fn transfer_to_sub_account(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(key_id): Path<String>,
    Json(body): Json<TransferToSubAccountRequest>,
) -> AppResult<impl IntoResponse> {
    let user = get_current_user(&headers, &state).await?;

    let amount_nano = if let Some(nano_str) = &body.amount_nano_usd {
        parse_nano_usd(nano_str)
            .map_err(|e| AppError::new(StatusCode::BAD_REQUEST, "invalid_request", e))?
    } else if let Some(usd_str) = &body.amount_usd {
        crate::users::currency::parse_usd_to_nano(usd_str)
            .map_err(|e| AppError::new(StatusCode::BAD_REQUEST, "invalid_request", e))?
    } else {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "amount_nano_usd or amount_usd is required",
        ));
    };

    if amount_nano <= 0 {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "transfer amount must be positive",
        ));
    }

    let is_admin = user.role.can_manage_system();
    let db = state.full_db();
    let api_key = db
        .user_store
        .get_api_key_by_id(&key_id)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?
        .ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "not_found", "API key not found"))?;

    if api_key.user_id != user.id {
        if !is_admin {
            return Err(AppError::new(
                StatusCode::NOT_FOUND,
                "not_found",
                "API key not found",
            ));
        }
        require_manageable_user(&state, &user, &api_key.user_id).await?;
    }

    let (key_balance, user_balance) = db
        .user_store
        .transfer_to_sub_account(&key_id, &api_key.user_id, amount_nano)
        .await
        .map_err(|e| match e.kind {
            crate::users::BillingErrorKind::InsufficientBalance => AppError::new(
                StatusCode::PAYMENT_REQUIRED,
                "insufficient_balance",
                e.message,
            ),
            _ => AppError::new(StatusCode::BAD_REQUEST, "invalid_request", e.message),
        })?;

    Ok(Json(json!({
        "success": true,
        "api_key_balance_nano_usd": key_balance.to_string(),
        "user_balance_nano_usd": user_balance.to_string(),
    })))
}
