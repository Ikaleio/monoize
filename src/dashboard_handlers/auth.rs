use super::extract::Json;
use crate::app::AppState;
use crate::captcha::CapVerifyError;
use crate::dashboard_handlers::session_helpers::{
    get_current_user, is_reserved_internal_username, is_valid_username,
};
use crate::db::WriteTransaction;
use crate::settings::SessionSettings;
use crate::users::currency::format_nano_to_usd;
use crate::users::{RegisterUserError, User, UserRole, UserStore, UserTodayUsage};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use monoize_core::error::{AppError, AppResult};
use sea_orm::ConnectionTrait;
use serde::{Deserialize, Serialize};
use serde_json::json;

const NONEXISTENT_USER_PASSWORD_HASH: &str = "$argon2id$v=19$m=19456,t=2,p=1$bW9ub2l6ZS1mYWtlLXNhbHQ$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegisterRequest {
    #[serde(default)]
    pub oauth: bool,
    pub username: String,
    pub password: String,
    pub invite_code: Option<String>,
    pub email: Option<String>,
    pub email_code: Option<String>,
    #[serde(default)]
    pub captcha_token: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
    #[serde(default)]
    pub captcha_token: String,
}

#[derive(Debug, Serialize)]
pub struct AuthResponse {
    pub token: String,
    pub user: UserResponse,
}

#[derive(Debug, Serialize)]
pub struct UserResponse {
    pub id: String,
    pub username: String,
    pub role: UserRole,
    pub created_at: String,
    pub last_login_at: Option<String>,
    pub enabled: bool,
    pub two_factor_enabled: bool,
    pub balance_nano_usd: String,
    pub balance_usd: String,
    pub balance_unlimited: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    pub email_verified: bool,
    pub include_public_groups: bool,
    pub group_ids: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_plan_group_ids: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub today_calls: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub today_cost_nano_usd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub today_cost_usd: Option<String>,
    /// Admin users list only: active subscription plan name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_plan_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_plan_expires_at: Option<String>,
    /// Set for admin sessions when the process started via deprecated bare `monoize`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub legacy_bare_startup: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub available_update: Option<String>,
}

impl UserResponse {
    pub fn from_user(u: User, today: Option<&UserTodayUsage>) -> Self {
        let balance_nano = u
            .balance_nano_usd
            .parse::<i128>()
            .expect("UserStore must validate persisted user balances");
        let (today_calls, today_cost_nano_usd, today_cost_usd) = match today {
            Some(row) => (
                Some(row.today_calls),
                Some(row.today_cost_nano_usd.to_string()),
                Some(format_nano_to_usd(row.today_cost_nano_usd)),
            ),
            None => (None, None, None),
        };
        Self {
            id: u.id,
            username: u.username,
            role: u.role,
            created_at: crate::timestamps::rfc3339(u.created_at),
            last_login_at: u.last_login_at.map(crate::timestamps::rfc3339),
            enabled: u.enabled,
            two_factor_enabled: false,
            balance_usd: format_nano_to_usd(balance_nano),
            balance_nano_usd: u.balance_nano_usd,
            balance_unlimited: u.balance_unlimited,
            email: u.email,
            email_verified: u.email_verified,
            include_public_groups: u.include_public_groups,
            group_ids: u.group_ids,
            active_plan_group_ids: None,
            today_calls,
            today_cost_nano_usd,
            today_cost_usd,
            active_plan_name: None,
            active_plan_expires_at: None,
            legacy_bare_startup: false,
            available_update: None,
        }
    }
}

impl From<User> for UserResponse {
    fn from(u: User) -> Self {
        Self::from_user(u, None)
    }
}

pub async fn user_response_from_store(
    store: &UserStore,
    user: User,
) -> Result<UserResponse, String> {
    let mut response = UserResponse::from(user);
    response.legacy_bare_startup =
        response.role.can_manage_system() && crate::app::is_legacy_bare_startup();
    response.two_factor_enabled = store
        .db
        .read()
        .query_one_raw(store.db.stmt(
            "SELECT 1 FROM user_two_factor WHERE user_id = $1 AND last_step IS NOT NULL",
            vec![response.id.clone().into()],
        ))
        .await
        .map_err(|e| e.to_string())?
        .is_some();
    response.active_plan_group_ids = store
        .get_active_billing_plan_group_ids(&response.id)
        .await?;
    Ok(response)
}

fn map_user_response_error(error: String) -> AppError {
    AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", error)
}

// Serialize changes to credentials and session creation even when no factor exists yet.
pub(super) async fn lock_account(
    store: &UserStore,
    id: &str,
) -> AppResult<(WriteTransaction, User)> {
    let tx = store
        .db
        .begin_write()
        .await
        .map_err(|e| map_user_response_error(e.to_string()))?;
    let sql = if store.db.is_postgres() {
        "SELECT * FROM users WHERE id = $1 FOR UPDATE"
    } else {
        "SELECT * FROM users WHERE id = $1"
    };
    let row = tx
        .query_one_raw(store.db.stmt(sql, vec![id.into()]))
        .await
        .map_err(|e| map_user_response_error(e.to_string()))?
        .ok_or_else(|| {
            AppError::new(
                StatusCode::UNAUTHORIZED,
                "invalid_credentials",
                "account unavailable",
            )
        })?;
    let group_rows = tx
        .query_all_raw(store.db.stmt(
            "SELECT group_id FROM user_groups WHERE user_id = $1 ORDER BY group_id ASC",
            vec![id.into()],
        ))
        .await
        .map_err(|e| map_user_response_error(e.to_string()))?;
    let mut group_ids = Vec::with_capacity(group_rows.len());
    for group_row in group_rows {
        let gid: String = group_row
            .try_get("", "group_id")
            .map_err(|e| map_user_response_error(e.to_string()))?;
        group_ids.push(gid);
    }
    let user = store
        .row_to_user(&row, group_ids)
        .map_err(map_user_response_error)?;
    Ok((tx, user))
}

pub(super) async fn finish_login(
    store: &UserStore,
    tx: WriteTransaction,
    user: User,
    session_settings: SessionSettings,
    protected: bool,
) -> AppResult<Response> {
    let session = store
        .insert_session(&*tx, &user.id, session_settings.ttl_days)
        .await
        .map_err(map_user_response_error)?;
    tx.commit()
        .await
        .map_err(|e| map_user_response_error(e.to_string()))?;
    store.update_last_login(&user.id).await.ok();
    let cookie = session_cookie(session_settings, Some(&session.token));
    let mut user = UserResponse::from(user);
    user.legacy_bare_startup =
        user.role.can_manage_system() && crate::app::is_legacy_bare_startup();
    user.two_factor_enabled = protected;
    user.active_plan_group_ids = store
        .get_active_billing_plan_group_ids(&user.id)
        .await
        .map_err(map_user_response_error)?;
    Ok((
        [
            (header::SET_COOKIE, cookie),
            (header::CACHE_CONTROL, "no-store".into()),
        ],
        Json(AuthResponse {
            token: session.token,
            user,
        }),
    )
        .into_response())
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateMeRequest {
    #[serde(
        default,
        deserialize_with = "monoize_core::monoize_routing::deserialize_nullable_override"
    )]
    pub email: Option<Option<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangePasswordRequest {
    pub current_password: String,
    pub new_password: String,
}

pub(super) fn registration_error(error: RegisterUserError) -> AppError {
    match error {
        RegisterUserError::IdentityTaken => AppError::new(
            StatusCode::CONFLICT,
            "oauth_linked",
            "identity is already linked",
        ),
        RegisterUserError::RegistrationDisabled => AppError::new(
            StatusCode::FORBIDDEN,
            "registration_disabled",
            "user registration is currently disabled",
        ),
        RegisterUserError::InviteRequired => AppError::new(
            StatusCode::BAD_REQUEST,
            "invite_required",
            "an invite code is required to register",
        )
        .with_param("invite_code"),
        RegisterUserError::Invite(error) => super::codes::invite_error(error),
        RegisterUserError::UsernameExists => AppError::new(
            StatusCode::CONFLICT,
            "username_exists",
            "username already exists",
        ),
        RegisterUserError::Email(error) => super::email::email_error(error, "email_code"),
        RegisterUserError::Storage(error) => {
            AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", error)
        }
    }
}

pub async fn register(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<RegisterRequest>,
) -> AppResult<impl IntoResponse> {
    if !is_valid_username(&body.username) {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_username",
            "username must be 3-22 characters, only letters, digits and underscores",
        ));
    }

    if is_reserved_internal_username(&body.username) {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "reserved_username",
            "username prefix _monoize_ is reserved",
        ));
    }

    let identity = if body.oauth {
        Some(super::oauth::registration_identity(&state, &headers).await?)
    } else {
        None
    };
    if identity.is_none() && body.password.len() < 8 {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_password",
            "password must be at least 8 characters",
        ));
    }

    let db = state.full_db();
    let user_store = &db.user_store;
    let settings_store = &db.settings_store;
    let proof = super::email::registration_proof(&state, &body).await?;

    let session_settings = settings_store
        .session_settings()
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;

    let registered = user_store
        .register_user_atomic(
            &body.username,
            &body.password,
            body.invite_code.as_deref(),
            session_settings.ttl_days,
            proof,
            identity.as_ref(),
        )
        .await
        .map_err(registration_error)?;

    if identity.is_some() {
        super::oauth::clear_proof(&state, &headers);
    }
    let mut user = UserResponse::from(registered.user);
    user.active_plan_group_ids = registered.active_plan_group_ids;
    if user.role.can_manage_system() {
        user.legacy_bare_startup = crate::app::is_legacy_bare_startup();
        state.update_settings_changed.notify_one();
    }
    let session = registered.session;
    let cookie = session_cookie(session_settings, Some(&session.token));
    let body = Json(AuthResponse {
        token: session.token,
        user,
    });
    Ok(([(axum::http::header::SET_COOKIE, cookie)], body).into_response())
}

pub async fn login(
    State(state): State<AppState>,
    Json(body): Json<LoginRequest>,
) -> AppResult<impl IntoResponse> {
    verify_captcha(&state, &body.captcha_token).await?;

    let user_store = &state.full_db().user_store;
    if is_reserved_internal_username(&body.username) {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "reserved_username",
            "username prefix _monoize_ is reserved",
        ));
    }

    let user = user_store
        .get_user_by_username(&body.username)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;

    let valid = verify_login_password(
        &body.password,
        user.as_ref().map(|user| user.password_hash.as_str()),
    )
    .await
    .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;

    let Some(user) = user else {
        return Err(AppError::new(
            StatusCode::UNAUTHORIZED,
            "invalid_credentials",
            "invalid username or password",
        ));
    };

    if !valid || user.password_hash.is_empty() {
        return Err(AppError::new(
            StatusCode::UNAUTHORIZED,
            "invalid_credentials",
            "invalid username or password",
        ));
    }

    if !user.enabled {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "account_disabled",
            "your account has been disabled",
        ));
    }

    super::two_factor::primary_verified(&state, user, None).await
}

async fn verify_login_password(
    password: &str,
    password_hash: Option<&str>,
) -> Result<bool, String> {
    UserStore::verify_password_async(
        password,
        password_hash
            .filter(|s| !s.is_empty())
            .unwrap_or(NONEXISTENT_USER_PASSWORD_HASH),
    )
    .await
}

pub async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    let token = crate::dashboard_handlers::session_helpers::extract_session_token(&headers)
        .ok_or_else(|| {
            AppError::new(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "missing dashboard session",
            )
        })?;

    let db = state.full_db();
    let session_settings = db
        .settings_store
        .session_settings()
        .await
        .map_err(map_user_response_error)?;
    db.user_store
        .delete_session(&token)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;

    let clear_cookie = session_cookie(session_settings, None);
    Ok((
        [(axum::http::header::SET_COOKIE, clear_cookie)],
        Json(json!({ "success": true })),
    )
        .into_response())
}
pub async fn get_me(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    let user = get_current_user(&headers, &state).await?;
    let mut response = user_response_from_store(&state.full_db().user_store, user)
        .await
        .map_err(map_user_response_error)?;
    if response.role.can_manage_system() {
        response.available_update = state.available_update.borrow().clone();
    }
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(response)))
}

fn is_valid_email(email: &str) -> bool {
    if email.len() > 254 || email.chars().any(char::is_whitespace) {
        return false;
    }
    let Some((local, domain)) = email.split_once('@') else {
        return false;
    };
    email.parse::<lettre::Address>().is_ok()
        && !local.is_empty()
        && !domain.contains('@')
        && domain.contains('.')
        && domain.split('.').all(|label| !label.is_empty())
}

/// Trims an email and maps blank input to `None` (US6). Rejects an invalid
/// address with `invalid_email` so every email write path reports one code.
pub(crate) fn normalize_email(email: Option<&str>) -> AppResult<Option<&str>> {
    let Some(email) = email.map(str::trim).filter(|email| !email.is_empty()) else {
        return Ok(None);
    };
    if !is_valid_email(email) {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_email",
            "email address is not valid",
        )
        .with_param("email"));
    }
    Ok(Some(email))
}

pub async fn update_me(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<UpdateMeRequest>,
) -> AppResult<impl IntoResponse> {
    let user = get_current_user(&headers, &state).await?;

    let user_store = &state.full_db().user_store;
    let email = body
        .email
        .as_ref()
        .map(|email| normalize_email(email.as_deref()))
        .transpose()?;

    user_store
        .update_user(
            &user.id,
            crate::users::UpdateUserInput {
                email,
                ..Default::default()
            },
        )
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;

    let updated_user = user_store
        .get_user_by_id(&user.id)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?
        .ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "not_found", "user not found"))?;

    let response = user_response_from_store(user_store, updated_user)
        .await
        .map_err(map_user_response_error)?;
    Ok(Json(response))
}

pub async fn change_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<ChangePasswordRequest>,
) -> AppResult<impl IntoResponse> {
    let user = get_current_user(&headers, &state).await?;

    if body.new_password.len() < 8 {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_password",
            "password must be at least 8 characters",
        )
        .with_param("new_password"));
    }

    let current_password_is_valid =
        super::oauth::password_or_verified(&state, &headers, &user, &body.current_password).await?;
    if !current_password_is_valid {
        return Err(AppError::new(
            StatusCode::UNAUTHORIZED,
            "invalid_current_password",
            "current password is incorrect",
        )
        .with_param("current_password"));
    }

    let db = state.full_db();
    let session_settings = db
        .settings_store
        .session_settings()
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;
    let session = db
        .user_store
        .change_password_and_rotate_session(
            &user.id,
            &user.password_hash,
            &body.new_password,
            session_settings.ttl_days,
        )
        .await
        .map_err(|e| {
            if e == "password changed concurrently" {
                AppError::new(
                    StatusCode::CONFLICT,
                    "password_changed",
                    "password changed during this request; retry with the current password",
                )
            } else {
                AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e)
            }
        })?;

    let cookie = session_cookie(session_settings, Some(&session.token));
    let user = db
        .user_store
        .get_user_by_id(&user.id)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?
        .ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "not_found", "user not found"))?;
    let user = user_response_from_store(&db.user_store, user)
        .await
        .map_err(map_user_response_error)?;
    let body = Json(AuthResponse {
        token: session.token,
        user,
    });
    Ok(([(axum::http::header::SET_COOKIE, cookie)], body).into_response())
}

pub(super) async fn verify_captcha(state: &AppState, token: &str) -> AppResult<()> {
    let enabled = state
        .full_db()
        .settings_store
        .is_captcha_enabled()
        .await
        .map_err(|error| {
            AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", error)
        })?;
    if !enabled {
        return Ok(());
    }
    state
        .cap_verifier
        .verify(token)
        .await
        .map_err(|error| match error {
            CapVerifyError::Required => AppError::new(
                StatusCode::BAD_REQUEST,
                "captcha_required",
                "complete the CAPTCHA before continuing",
            ),
            CapVerifyError::Invalid => AppError::new(
                StatusCode::BAD_REQUEST,
                "captcha_invalid",
                "CAPTCHA verification failed; complete a new challenge",
            ),
            CapVerifyError::Unavailable => AppError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "captcha_unavailable",
                "CAPTCHA verification is temporarily unavailable",
            ),
        })
}

fn session_cookie(settings: SessionSettings, token: Option<&str>) -> String {
    let secure = if settings.cookie_secure {
        "; Secure"
    } else {
        ""
    };
    let (token, max_age) = match token {
        Some(token) => (token, settings.ttl_days.saturating_mul(86400)),
        None => ("", 0),
    };
    format!("monoize_session={token}; HttpOnly; SameSite=Strict{secure}; Path=/; Max-Age={max_age}")
}
