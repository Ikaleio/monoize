use super::extract::{Json, Query};
use crate::app::AppState;
use crate::dashboard_handlers::auth::{UserResponse, normalize_email, user_response_from_store};
use crate::dashboard_handlers::session_helpers::{
    access_token, is_reserved_internal_username, is_valid_username, require_admin,
    require_fundable_user, require_manageable_user,
};
use crate::users::BillingErrorKind;
use crate::users::currency::{format_nano_to_usd, parse_nano_usd, parse_usd_to_nano};
use crate::users::store::balance_adjustments::Adjustment;
use crate::users::{AdminUpdateError, AdminUpdateUserInput, UserRole, UserTodayUsage};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use jiff::Timestamp;
use monoize_core::error::{AppError, AppResult};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;

/// Upper bound for the user-visible admin balance note (ledger `meta.note`).
const MAX_BALANCE_NOTE_CHARS: usize = 200;

fn default_true() -> bool {
    true
}

#[derive(Debug, Default, Deserialize)]
#[serde(untagged)]
pub enum RequestedRole {
    #[default]
    #[serde(skip)]
    Omitted,
    Known(UserRole),
    Invalid(serde::de::IgnoredAny),
}

impl RequestedRole {
    fn resolve(&self) -> AppResult<Option<UserRole>> {
        match self {
            Self::Omitted => Ok(None),
            Self::Known(role) => Ok(Some(*role)),
            Self::Invalid(_) => Err(AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_role",
                "role must be user, admin or super_admin",
            )
            .with_param("role")),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateUserRequest {
    pub username: String,
    pub password: String,
    #[serde(default)]
    pub role: RequestedRole,
    #[serde(default = "default_true")]
    pub include_public_groups: bool,
    #[serde(default)]
    pub group_ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateUserRequest {
    #[serde(default)]
    pub disable_two_factor: bool,
    pub username: Option<String>,
    pub password: Option<String>,
    #[serde(default)]
    pub role: RequestedRole,
    pub enabled: Option<bool>,
    pub balance_nano_usd: Option<String>,
    pub balance_usd: Option<String>,
    /// Signed nano-USD amount added to the locked current balance.
    pub balance_delta_nano_usd: Option<String>,
    /// Compare-and-set guard for an absolute balance write.
    pub expected_balance_nano_usd: Option<String>,
    /// Optional user-visible note stored on the `admin_adjustment` ledger row.
    pub balance_note: Option<String>,
    pub balance_unlimited: Option<bool>,
    #[serde(
        default,
        deserialize_with = "monoize_core::monoize_routing::deserialize_nullable_override"
    )]
    pub email: Option<Option<String>>,
    pub email_verified: Option<bool>,
    pub include_public_groups: Option<bool>,
    pub group_ids: Option<Vec<String>>,
}

#[derive(Deserialize)]
pub struct UsersQuery {
    username: Option<String>,
    search: Option<String>,
    limit: Option<i64>,
    #[serde(default)]
    offset: i64,
}

pub async fn list_users(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<UsersQuery>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    if query.limit.is_some_and(|limit| !(1..=200).contains(&limit)) {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "limit must be 1–200",
        )
        .with_param("limit"));
    }
    if query.offset < 0 {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "offset must be nonnegative",
        )
        .with_param("offset"));
    }
    let user_store = &state.full_db().user_store;
    let (users, total) = user_store
        .list_users(query.username, query.search, query.limit, query.offset)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;
    let count = [("x-total-count", total.to_string())];
    if users.is_empty() {
        return Ok((count, Json(Vec::<UserResponse>::new())));
    }
    let today_start = crate::timestamps::rfc3339(crate::timestamps::day_start(Timestamp::now(), 0));
    let usage_rows = user_store
        .get_users_today_usage(&today_start, &users)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;

    let usage_by_id: HashMap<_, _> = usage_rows
        .into_iter()
        .map(|row| (row.user_id.clone(), row))
        .collect();
    let zero_usage = UserTodayUsage {
        user_id: String::new(),
        today_calls: 0,
        today_cost_nano_usd: 0,
    };
    let mut plans = user_store
        .list_active_plan_summaries(&users)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;

    let protected_users = super::two_factor::enabled_users(user_store, &users).await?;
    let responses: Vec<UserResponse> = users
        .into_iter()
        .map(|user| {
            let today = usage_by_id.get(&user.id).unwrap_or(&zero_usage);
            let plan = plans.remove(&user.id);
            let mut response = UserResponse::from_user(user, Some(today));
            response.two_factor_enabled = protected_users.contains(&response.id);
            if let Some((plan_name, expires_at, plan_group_ids)) = plan {
                response.active_plan_name = Some(plan_name);
                response.active_plan_expires_at = Some(crate::timestamps::rfc3339(expires_at));
                response.active_plan_group_ids = Some(plan_group_ids);
            }
            response
        })
        .collect();
    Ok((count, Json(responses)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BalanceAdjustmentRequest {
    delta_usd: Option<String>,
    delta_nano_usd: Option<String>,
    note: Option<String>,
}

pub async fn adjust_balance(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
    Json(body): Json<BalanceAdjustmentRequest>,
) -> AppResult<impl IntoResponse> {
    let admin = require_admin(&headers, &state).await?;
    let mut keys = headers.get_all("idempotency-key").iter();
    let key = keys
        .next()
        .and_then(|h| h.to_str().ok())
        .filter(|key| !key.trim().is_empty() && key.len() <= 128 && keys.next().is_none())
        .ok_or_else(|| {
            AppError::new(
                StatusCode::BAD_REQUEST,
                "idempotency_key_required",
                "Idempotency-Key must contain 1–128 characters",
            )
        })?;
    let delta = match (body.delta_usd, body.delta_nano_usd) {
        (Some(usd), None) => {
            if usd
                .trim()
                .split_once('.')
                .is_some_and(|(_, decimals)| decimals.len() > 9)
            {
                return Err(AppError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "delta_usd supports at most nine decimal places",
                )
                .with_param("delta_usd"));
            }
            parse_usd_to_nano(&usd).map_err(|_| {
                AppError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "delta_usd must be a signed decimal amount",
                )
                .with_param("delta_usd")
            })?
        }
        (None, Some(nano)) => parse_nano_usd(&nano).map_err(|_| {
            AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "delta_nano_usd must be a signed integer",
            )
            .with_param("delta_nano_usd")
        })?,
        _ => {
            return Err(AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "supply exactly one of delta_usd or delta_nano_usd",
            )
            .with_param("delta_usd"));
        }
    };
    if body
        .note
        .as_ref()
        .is_some_and(|s| s.chars().count() > MAX_BALANCE_NOTE_CHARS)
    {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            format!("note must be at most {MAX_BALANCE_NOTE_CHARS} characters"),
        )
        .with_param("note"));
    }
    require_fundable_user(&state, &admin, &user_id).await?;
    let result = state
        .full_db()
        .user_store
        .adjust_balance_once(&admin.id, &user_id, key, delta, body.note)
        .await
        .map_err(|e| match e.kind {
            BillingErrorKind::Overflow => {
                AppError::new(StatusCode::BAD_REQUEST, "invalid_balance", e.message)
            }
            BillingErrorKind::NotFound => {
                AppError::new(StatusCode::NOT_FOUND, "not_found", e.message)
            }
            _ => AppError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal_error",
                e.message,
            ),
        })?;
    let (status, balance) = match result {
        Adjustment::Applied(balance) => (StatusCode::CREATED, balance),
        Adjustment::Replayed(balance) => (StatusCode::OK, balance),
        Adjustment::KeyReused => {
            return Err(AppError::new(
                StatusCode::CONFLICT,
                "idempotency_key_reused",
                "Idempotency-Key was used for a different adjustment",
            ));
        }
    };
    Ok((
        status,
        Json(json!({
            "balance_nano_usd": balance.to_string(),
            "balance_usd": format_nano_to_usd(balance),
            "replayed": status == StatusCode::OK,
        })),
    ))
}

pub async fn get_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;

    let user_store = &state.full_db().user_store;

    let user = user_store
        .get_user_by_id(&user_id)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?
        .ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "not_found", "user not found"))?;

    let response = user_response_from_store(user_store, user)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;
    Ok(Json(response))
}

pub async fn create_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<CreateUserRequest>,
) -> AppResult<impl IntoResponse> {
    let current_user = require_admin(&headers, &state).await?;

    let user_store = &state.full_db().user_store;

    let role = body.role.resolve()?.unwrap_or(UserRole::User);

    if !current_user.role.can_assign_role(role) {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "you cannot assign this role",
        ));
    }

    if !is_valid_username(&body.username) {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_username",
            "username must be 3-22 characters, only letters, digits and underscores",
        )
        .with_param("username"));
    }

    if is_reserved_internal_username(&body.username) {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "reserved_username",
            "username prefix _monoize_ is reserved",
        )
        .with_param("username"));
    }

    if body.password.len() < 8 {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_password",
            "password must be at least 8 characters",
        )
        .with_param("password"));
    }

    if user_store
        .get_user_by_username(&body.username)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?
        .is_some()
    {
        return Err(AppError::new(
            StatusCode::CONFLICT,
            "username_exists",
            "username already exists",
        )
        .with_param("username"));
    }

    let user = user_store
        .create_user(
            &body.username,
            &body.password,
            role,
            body.include_public_groups,
            &body.group_ids,
        )
        .await
        .map_err(|e| {
            if e == "username already exists" {
                AppError::new(StatusCode::CONFLICT, "username_exists", e).with_param("username")
            } else if e.starts_with("unknown group id") || e.starts_with("at most") {
                AppError::new(StatusCode::BAD_REQUEST, "invalid_request", e)
            } else {
                AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e)
            }
        })?;

    let response = user_response_from_store(user_store, user)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;
    Ok((StatusCode::CREATED, Json(response)))
}

pub async fn update_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
    Json(body): Json<UpdateUserRequest>,
) -> AppResult<impl IntoResponse> {
    let current_user = require_admin(&headers, &state).await?;

    let user_store = &state.full_db().user_store;

    let target_user = require_manageable_user(&state, &current_user, &user_id).await?;
    if (body.username.is_some()
        || body.password.is_some()
        || body.disable_two_factor
        || body.email_verified.is_some())
        && access_token(&headers).is_some()
    {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "token_not_allowed",
            "access tokens cannot change sign-in credentials; sign in to the dashboard",
        ));
    }
    let new_role = validate_user_update(&current_user, &target_user, &user_id, &body)?;

    let email = body
        .email
        .as_ref()
        .map(|email| normalize_email(email.as_deref()).map(|email| email.map(str::to_string)))
        .transpose()?;

    let balance_nano_override = if let Some(ref raw_nano) = body.balance_nano_usd {
        Some(raw_nano.clone())
    } else if let Some(ref raw_usd) = body.balance_usd {
        Some(
            parse_usd_to_nano(raw_usd)
                .map_err(|_| {
                    AppError::new(
                        StatusCode::BAD_REQUEST,
                        "invalid_balance",
                        "invalid balance_usd",
                    )
                    .with_param("balance")
                })?
                .to_string(),
        )
    } else {
        None
    };
    if balance_nano_override.is_some() && body.balance_delta_nano_usd.is_some() {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "balance_delta_nano_usd cannot be combined with an absolute balance",
        ));
    }
    if body.expected_balance_nano_usd.is_some() && balance_nano_override.is_none() {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "expected_balance_nano_usd requires an absolute balance",
        ));
    }
    let balance_note = body
        .balance_note
        .as_deref()
        .map(str::trim)
        .filter(|note| !note.is_empty())
        .map(str::to_string);
    if balance_note
        .as_ref()
        .is_some_and(|note| note.chars().count() > MAX_BALANCE_NOTE_CHARS)
    {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            format!("balance_note must be at most {MAX_BALANCE_NOTE_CHARS} characters"),
        )
        .with_param("balance_note"));
    }

    user_store
        .admin_update_user_atomic(
            &user_id,
            AdminUpdateUserInput {
                disable_two_factor: body.disable_two_factor,
                username: body.username,
                password: body.password,
                role: new_role,
                enabled: body.enabled,
                balance_nano_usd: balance_nano_override,
                balance_delta_nano_usd: body.balance_delta_nano_usd,
                expected_balance_nano_usd: body.expected_balance_nano_usd,
                balance_note,
                balance_unlimited: body.balance_unlimited,
                email,
                email_verified: body.email_verified,
                include_public_groups: body.include_public_groups,
                group_ids: body.group_ids,
            },
            &current_user.id,
        )
        .await
        .map_err(map_user_update_error)?;

    let updated_user = user_store
        .get_user_by_id(&user_id)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?
        .ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "not_found", "user not found"))?;

    let response = user_response_from_store(user_store, updated_user)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;
    Ok(Json(response))
}

pub async fn delete_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
) -> AppResult<impl IntoResponse> {
    let current_user = require_admin(&headers, &state).await?;

    let user_store = &state.full_db().user_store;

    let target_user = require_manageable_user(&state, &current_user, &user_id).await?;

    if target_user.role == UserRole::SuperAdmin {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "cannot delete super admin account",
        ));
    }

    if current_user.id == user_id {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "cannot delete your own account",
        ));
    }

    user_store
        .delete_user(&user_id)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;
    Ok(Json(json!({ "success": true })))
}

fn validate_user_update(
    current_user: &crate::users::User,
    target_user: &crate::users::User,
    user_id: &str,
    body: &UpdateUserRequest,
) -> AppResult<Option<UserRole>> {
    let new_role = body.role.resolve()?;
    if let Some(role) = new_role
        && !current_user.role.can_assign_role(role)
    {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "you cannot assign this role",
        ));
    }

    if let Some(ref username) = body.username {
        if !is_valid_username(username) {
            return Err(AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_username",
                "username must be 3-22 characters, only letters, digits and underscores",
            )
            .with_param("username"));
        }
        if is_reserved_internal_username(username) {
            return Err(AppError::new(
                StatusCode::BAD_REQUEST,
                "reserved_username",
                "username prefix _monoize_ is reserved",
            )
            .with_param("username"));
        }
    }

    if let Some(ref password) = body.password
        && password.len() < 8
    {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_password",
            "password must be at least 8 characters",
        )
        .with_param("password"));
    }

    if body.enabled == Some(false) && current_user.id == user_id {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "cannot_disable_self",
            "you cannot disable your own account",
        ));
    }

    if body.disable_two_factor
        && (current_user.id == user_id || !current_user.role.can_assign_role(target_user.role))
    {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "cannot disable two-factor authentication for this account",
        ));
    }

    Ok(new_role)
}

fn map_user_update_error(e: AdminUpdateError) -> AppError {
    match e {
        AdminUpdateError::BalanceChanged => AppError::new(
            StatusCode::CONFLICT,
            "balance_changed",
            "balance changed since it was read",
        )
        .with_param("balance"),
        AdminUpdateError::Email(error) => super::email::email_error(error, "email"),
        AdminUpdateError::Other(e) => {
            if e.starts_with("unknown group id") {
                AppError::new(StatusCode::BAD_REQUEST, "invalid_request", e)
            } else if e.contains("not found") {
                AppError::new(StatusCode::NOT_FOUND, "not_found", e)
            } else if e.contains("invalid") {
                AppError::new(StatusCode::BAD_REQUEST, "invalid_balance", e).with_param("balance")
            } else {
                AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e)
            }
        }
    }
}
