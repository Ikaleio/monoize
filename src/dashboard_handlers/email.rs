use super::auth::{self, RegisterRequest, normalize_email, verify_captcha};
use super::extract::Json;
use super::session_helpers::{
    TokenAccess, get_current_user, require_admin, require_manageable_user,
};
use crate::app::AppState;
use crate::mail::{self, Language, Mail};
use crate::settings::{RegistrationMode, SystemSettings, smtp::SmtpUpdate};
use crate::users::{
    RegisterUserError, UserStore,
    store::email::{COOLDOWN, EmailError, Proof},
};
use axum::{
    Extension, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use monoize_core::error::{AppError, AppResult};
use serde::Deserialize;
use serde_json::json;

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/dashboard/settings/smtp/test", post(test_smtp))
        .route("/dashboard/auth/email-code", post(send_registration_code))
        .route("/dashboard/auth/email/verify/send", post(send_own_code))
        .route("/dashboard/auth/email/verify", post(verify_own))
        .route(
            "/dashboard/auth/password-reset/request",
            post(request_reset),
        )
        .route("/dashboard/auth/password-reset", post(reset_password))
        .route(
            "/dashboard/users/{user_id}/password-reset-link",
            post(admin_reset_link),
        )
}

fn internal(error: String) -> AppError {
    AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", error)
}

pub(super) fn email_error(error: EmailError, field: &str) -> AppError {
    let (code, message) = match error {
        EmailError::Required => {
            return AppError::new(
                StatusCode::BAD_REQUEST,
                "email_required",
                "enter an email address",
            )
            .with_param("email");
        }
        EmailError::InUse => {
            return AppError::new(
                StatusCode::CONFLICT,
                "email_in_use",
                "another account has verified this address",
            )
            .with_param("email");
        }
        EmailError::CodeRequired => ("email_code_required", "enter the verification code"),
        EmailError::Invalid => (
            "email_code_invalid",
            "this verification code is invalid; check it or request a new one",
        ),
        EmailError::Expired => (
            "email_code_expired",
            "this verification code has expired; request a new one",
        ),
        EmailError::Storage(_) => return internal("could not complete the email operation".into()),
    };
    AppError::new(StatusCode::BAD_REQUEST, code, message).with_param(field)
}

fn address(value: Option<&str>) -> AppResult<&str> {
    normalize_email(value)?.ok_or_else(|| email_error(EmailError::Required, "email"))
}

async fn settings(state: &AppState) -> AppResult<SystemSettings> {
    state
        .full_db()
        .settings_store
        .mail_settings()
        .await
        .map_err(internal)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TestMail {
    to: String,
    site_name: Option<String>,
    #[serde(flatten)]
    smtp: SmtpUpdate,
}

async fn test_smtp(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<TestMail>,
) -> AppResult<Response> {
    require_admin(&headers, &state).await?;
    let to = address(Some(&body.to)).map_err(|e| e.with_param("to"))?;
    let mut config = settings(&state).await?;
    config.smtp.apply(body.smtp)?;
    config.smtp.require_smtp()?;
    if let Some(name) = body.site_name {
        config.site_name = name;
    }
    if let Err(failure) =
        mail::send(&config, to, Language::from_headers(&headers), Mail::Test).await
    {
        let mut error = json!({
            "type": "api_error",
            "code": "smtp_test_failed",
            "param": failure.stage,
            "message": failure.redacted(&config.smtp, to),
        });
        if let Some(reason) = failure.reason {
            error["reason"] = reason.into();
        }
        return Ok((StatusCode::BAD_GATEWAY, Json(json!({"error":error}))).into_response());
    }
    Ok(Json(json!({})).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CodeRequest {
    email: Option<String>,
    #[serde(default)]
    captcha_token: String,
    invite_code: Option<String>,
}

async fn reserve(
    store: &UserStore,
    headers: &HeaderMap,
    address: &str,
    reset: bool,
) -> AppResult<Option<Response>> {
    let ip = monoize_core::client_ip::canonical_client_ip_from_headers(headers)
        .map(|ip| ip.to_string())
        .unwrap_or_default();
    let seconds = store
        .reserve_email(address, &ip, reset)
        .await
        .map_err(|e| email_error(e, "email"))?;
    Ok(seconds.map(|seconds| {
        let error = json!({
            "type": "rate_limit_error",
            "code": "email_rate_limited",
            "message": "wait before requesting another email",
            "retry_after_seconds": seconds,
        });
        (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, seconds.to_string())],
            Json(json!({"error": error})),
        )
            .into_response()
    }))
}

async fn send_registration_code(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<CodeRequest>,
) -> AppResult<Response> {
    let config = settings(&state).await?;
    config.require_email()?;
    if config.oauth_only_registration {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "oauth_only_registration",
            "registration is limited to OAuth 2 providers",
        ));
    }
    if !config.email_verification_required {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "registration does not require email verification",
        ));
    }
    if config.registration_mode == RegistrationMode::Closed {
        return Err(auth::registration_error(
            RegisterUserError::RegistrationDisabled,
        ));
    }
    verify_captcha(&state, &body.captcha_token).await?;
    let address = address(body.email.as_deref())?;
    let store = &state.full_db().user_store;
    if config.registration_mode == RegistrationMode::Invite
        || body
            .invite_code
            .as_deref()
            .is_some_and(|code| !code.trim().is_empty())
    {
        store
            .check_registration_invite(body.invite_code.as_deref())
            .await
            .map_err(auth::registration_error)?;
    }
    send_code(store, &config, &headers, address, None).await
}

async fn send_own_code(State(state): State<AppState>, headers: HeaderMap) -> AppResult<Response> {
    let user = get_current_user(&headers, &state).await?;
    let address = address(user.email.as_deref())?;
    if user.email_verified {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "this email address is already verified",
        )
        .with_param("email"));
    }
    let config = settings(&state).await?;
    config.require_email()?;
    send_code(
        &state.full_db().user_store,
        &config,
        &headers,
        address,
        Some(&user.id),
    )
    .await
}

async fn send_code(
    store: &UserStore,
    config: &SystemSettings,
    headers: &HeaderMap,
    address: &str,
    user_id: Option<&str>,
) -> AppResult<Response> {
    if let Some(response) = reserve(store, headers, address, false).await? {
        return Ok(response);
    }
    let account = if user_id.is_none() {
        store
            .verified_account(address)
            .await
            .map_err(|e| email_error(e, "email"))?
    } else {
        None
    };
    let code;
    let (recipient, mail) = if let Some((name, verified)) = &account {
        store
            .issue_decoy_email_code(address)
            .await
            .map_err(|e| email_error(e, "code"))?;
        (verified.as_str(), Mail::Existing(name))
    } else {
        code = store
            .issue_email_code(address, user_id)
            .await
            .map_err(|e| email_error(e, "code"))?;
        (address, Mail::Code(&code))
    };
    mail::send(config, recipient, Language::from_headers(headers), mail)
        .await
        .map_err(|failure| {
            tracing::warn!(stage = failure.stage, "email delivery failed");
            AppError::new(
                StatusCode::BAD_GATEWAY,
                "email_send_failed",
                "could not send the email; try again later or contact the administrator",
            )
        })?;
    Ok(Json(json!({"retry_after_seconds":COOLDOWN})).into_response())
}

pub(super) async fn registration_proof<'a>(
    state: &AppState,
    body: &'a RegisterRequest,
) -> AppResult<Option<Proof<'a>>> {
    let db = state.full_db();
    let required = db
        .settings_store
        .get("email_verification_required")
        .await
        .map_err(internal)?
        .as_deref()
        == Some("true");
    if !required
        || !db
            .user_store
            .has_registered_users(db.db_pool.read())
            .await
            .map_err(internal)?
    {
        verify_captcha(state, &body.captcha_token).await?;
        return Ok(None);
    }
    let address = address(body.email.as_deref())?;
    let code = body.email_code.as_deref().unwrap_or_default();
    db.user_store
        .check_email_code(address, None, code)
        .await
        .map(Some)
        .map_err(|e| email_error(e, "email_code"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Verify {
    #[serde(default)]
    code: String,
}

async fn verify_own(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Verify>,
) -> AppResult<impl IntoResponse> {
    let user = get_current_user(&headers, &state).await?;
    let address = address(user.email.as_deref())?;
    let store = &state.full_db().user_store;
    let proof = store
        .check_email_code(address, Some(&user.id), &body.code)
        .await
        .map_err(|e| email_error(e, "code"))?;
    store
        .verify_email(&user.id, proof)
        .await
        .map_err(|e| email_error(e, "code"))?;
    auth::get_me(State(state), headers).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResetRequest {
    email: Option<String>,
    #[serde(default)]
    captcha_token: String,
}

async fn request_reset(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<ResetRequest>,
) -> AppResult<Response> {
    let config = settings(&state).await?;
    config.require_email()?;
    verify_captcha(&state, &body.captcha_token).await?;
    let address = address(body.email.as_deref())?;
    let store = &state.full_db().user_store;
    if let Some(response) = reserve(store, &headers, address, true).await? {
        return Ok(response);
    }
    let address = address.to_owned();
    let language = Language::from_headers(&headers);
    tokio::spawn(async move {
        let mail = match state.full_db().user_store.create_reset_mail(&address).await {
            Ok(Some(mail)) => mail,
            Ok(None) => return,
            Err(_) => {
                tracing::warn!("could not create password reset link");
                return;
            }
        };
        let url = format!(
            "{}/reset-password#token={}",
            config.recharge_public_origin, mail.link.token
        );
        if let Err(failure) = mail::send(
            &config,
            &mail.address,
            language,
            Mail::Reset(&mail.username, &url),
        )
        .await
        {
            tracing::warn!(stage = failure.stage, "password reset mail delivery failed");
        }
    });
    Ok((StatusCode::ACCEPTED, Json(json!({}))).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reset {
    token: String,
    new_password: String,
}

async fn reset_password(
    State(state): State<AppState>,
    Json(body): Json<Reset>,
) -> AppResult<impl IntoResponse> {
    if body.new_password.len() < 8 {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_password",
            "password must be at least 8 characters",
        )
        .with_param("new_password"));
    }
    if !state
        .full_db()
        .user_store
        .reset_password(&body.token, &body.new_password)
        .await
        .map_err(|e| email_error(e, "token"))?
    {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "reset_link_invalid",
            "this password reset link is invalid or expired; request a new one",
        )
        .with_param("token"));
    }
    Ok(Json(json!({})))
}

async fn admin_reset_link(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    access: Option<Extension<TokenAccess>>,
) -> AppResult<impl IntoResponse> {
    if access.is_some() {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "token_not_allowed",
            "sign in to the dashboard to create a password reset link",
        ));
    }
    let actor = require_admin(&headers, &state).await?;
    require_manageable_user(&state, &actor, &id).await?;
    let link = state
        .full_db()
        .user_store
        .admin_reset_link(&id, &actor.id)
        .await
        .map_err(|e| email_error(e, "token"))?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(link)))
}
