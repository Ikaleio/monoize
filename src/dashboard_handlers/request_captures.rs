//! Shows the captures of requests. A normal user sees what their client sent and got, and nothing
//! of the way in between.

use super::extract::{Json, Query};
use crate::app::AppState;
use crate::dashboard_handlers::session_helpers::get_current_user;
use crate::request_capture::{CaptureRecord, ReadError};
use crate::users::{User, UserRole};
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use jiff::Timestamp;
use monoize_core::error::{AppError, AppResult};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Debug, Deserialize)]
pub struct RequestCaptureQuery {
    /// Two users can choose the same request id.
    user_id: Option<String>,
    /// Without it, the newest capture of the request.
    id: Option<String>,
    #[serde(rename = "ref")]
    reference: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PinRequest {
    pinned: bool,
}

/// Also the answer to a caller who may not see the capture.
fn capture_not_found() -> AppError {
    AppError::new(
        StatusCode::NOT_FOUND,
        "capture_not_found",
        "request capture not found",
    )
}

fn internal_error(message: String) -> AppError {
    AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", message)
}

fn caller_may_view(caller: &User, owner_id: &str, owner: Option<&User>) -> bool {
    if owner_id == caller.id {
        return true;
    }
    match caller.role {
        UserRole::User => false,
        UserRole::Admin | UserRole::SuperAdmin => {
            owner.is_some_and(|owner| owner.role == UserRole::User)
        }
    }
}

struct Found {
    record: CaptureRecord,
    owner: Option<User>,
    is_admin: bool,
}

async fn find(
    state: &AppState,
    headers: &HeaderMap,
    request_id: &str,
    query: &RequestCaptureQuery,
) -> AppResult<Found> {
    let caller = get_current_user(headers, state).await?;
    let user_id = query.user_id.as_deref().filter(|id| !id.is_empty());
    let records = state
        .request_capture
        .find(request_id, user_id)
        .await
        .map_err(internal_error)?;
    let users = &state.full_db().user_store;
    let mut owners: HashMap<String, Option<User>> = HashMap::new();
    for record in records {
        if query.id.as_deref().is_some_and(|id| id != record.id()) {
            continue;
        }
        if !owners.contains_key(&record.user_id) {
            let owner = users.get_user_by_id(&record.user_id).await;
            owners.insert(record.user_id.clone(), owner.map_err(internal_error)?);
        }
        let owner = &owners[&record.user_id];
        if caller_may_view(&caller, &record.user_id, owner.as_ref()) {
            return Ok(Found {
                owner: owner.clone(),
                is_admin: caller.role != UserRole::User,
                record,
            });
        }
    }
    Err(capture_not_found())
}

async fn unreadable(state: &AppState, record: &CaptureRecord, error: ReadError) -> AppError {
    match error {
        ReadError::Missing => {
            if let Err(error) = state.request_capture.forget(&record.file_name).await {
                tracing::warn!("cannot drop the row of a missing request capture: {error}");
            }
            capture_not_found()
        }
        ReadError::Damaged(message) => AppError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "capture_unreadable",
            message,
        ),
    }
}

fn expires_at(pinned: bool, unix_ms: i64) -> Value {
    match Timestamp::from_millisecond(unix_ms) {
        Ok(at) if !pinned => json!(format!("{at:.3}")),
        _ => Value::Null,
    }
}

pub async fn get_request_capture(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(request_id): Path<String>,
    Query(query): Query<RequestCaptureQuery>,
) -> AppResult<impl IntoResponse> {
    let Found {
        record,
        owner,
        is_admin,
    } = find(&state, &headers, &request_id, &query).await?;
    let mut shown = match state.request_capture.view(&record, is_admin).await {
        Ok(shown) => shown,
        Err(error) => return Err(unreadable(&state, &record, error).await),
    };
    let known = json!({
        "id": record.id(),
        "request_id": record.request_id,
        "created_at": record.created_at,
        "owner": {
            "id": record.user_id,
            "username": owner.map(|owner| owner.username),
        },
        "expires_at": expires_at(record.pinned, record.expires_at_unix_ms),
        "pinned": record.pinned,
        "can_pin": is_admin,
    });
    if let Value::Object(known) = known {
        shown.extend(known);
    }
    Ok(Json(shown))
}

pub async fn get_request_capture_text(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(request_id): Path<String>,
    Query(query): Query<RequestCaptureQuery>,
) -> AppResult<impl IntoResponse> {
    let found = find(&state, &headers, &request_id, &query).await?;
    let reference = query.reference.ok_or_else(capture_not_found)?;
    let captures = &state.request_capture;
    match captures
        .text(&found.record, found.is_admin, reference)
        .await
    {
        Ok(text) => text.ok_or_else(capture_not_found),
        Err(error) => Err(unreadable(&state, &found.record, error).await),
    }
}

pub async fn download_request_capture(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(request_id): Path<String>,
    Query(query): Query<RequestCaptureQuery>,
) -> AppResult<Response> {
    let found = find(&state, &headers, &request_id, &query).await?;
    let lines = state.request_capture.export(&found.record, found.is_admin);
    let name = format!(
        "attachment; filename=\"capture-{}.jsonl\"",
        found.record.id()
    );
    let headers = [
        (header::CONTENT_TYPE, "application/x-ndjson".to_owned()),
        (header::CONTENT_DISPOSITION, name),
    ];
    Ok((headers, Body::from_stream(lines)).into_response())
}

/// Only for admins, because a pinned capture takes room until somebody lets it go.
pub async fn pin_request_capture(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(request_id): Path<String>,
    Query(query): Query<RequestCaptureQuery>,
    Json(PinRequest { pinned }): Json<PinRequest>,
) -> AppResult<impl IntoResponse> {
    let found = find(&state, &headers, &request_id, &query).await?;
    if !found.is_admin {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "only admins can pin request captures",
        ));
    }
    let expires = state
        .request_capture
        .pin(&found.record, pinned)
        .await
        .map_err(internal_error)?;
    Ok(Json(json!({
        "pinned": pinned,
        "expires_at": expires_at(pinned, expires),
    })))
}
