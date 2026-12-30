use super::extract::Json;
use super::session_helpers::get_current_user;
use crate::app::AppState;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use jiff::Timestamp;
use monoize_core::error::{AppError, AppResult};
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CreateRequest {
    name: String,
    expires_in_days: Option<i64>,
    read_only: bool,
    admin: bool,
}

fn internal(error: String) -> AppError {
    AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", error)
}

/// Strip userinfo, paths and query strings that can contain credentials.
pub(super) fn public_origin(url: &str) -> String {
    reqwest::Url::parse(url)
        .map(|url| url.origin().ascii_serialization())
        .unwrap_or_default()
}

pub(crate) async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    let user = get_current_user(&headers, &state).await?;
    let items = state
        .full_db()
        .user_store
        .list_access_tokens(&user.id)
        .await
        .map_err(internal)?;
    Ok(Json(items))
}

pub(crate) async fn create(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<CreateRequest>,
) -> AppResult<impl IntoResponse> {
    let user = get_current_user(&headers, &state).await?;
    if body.admin && !user.role.can_manage_users() {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "only admins can grant admin access",
        ));
    }
    let name = body.name.trim();
    if name.is_empty() || name.chars().count() > 64 {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "name must be 1-64 characters",
        )
        .with_param("name"));
    }
    let created_at = Timestamp::now();
    let expires_at = body
        .expires_in_days
        .map(|days| {
            let invalid = || {
                AppError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "expires_in_days must be a positive integer within the supported date range",
                )
                .with_param("expires_in_days")
            };
            if days < 1 {
                return Err(invalid());
            }
            crate::timestamps::expires_after_days(created_at, days).map_err(|_| invalid())
        })
        .transpose()?;
    let created = state
        .full_db()
        .user_store
        .create_access_token(
            &user.id,
            name,
            body.read_only,
            body.admin,
            created_at,
            expires_at,
        )
        .await
        .map_err(internal)?
        .ok_or_else(|| {
            AppError::new(
                StatusCode::FORBIDDEN,
                "max_access_tokens_reached",
                "the limit is 50 access tokens; revoke one to create another",
            )
        })?;
    Ok((
        StatusCode::CREATED,
        [(header::CACHE_CONTROL, "no-store")],
        Json(created),
    ))
}

pub(crate) async fn revoke(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> AppResult<impl IntoResponse> {
    let user = get_current_user(&headers, &state).await?;
    let revoked = state
        .full_db()
        .user_store
        .revoke_access_token(&user.id, &id)
        .await
        .map_err(internal)?;
    if !revoked {
        return Err(AppError::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "access token not found",
        ));
    }
    Ok(Json(json!({ "success": true })))
}
