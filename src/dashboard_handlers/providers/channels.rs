use super::{provider_write_error, reconcile_channels};
use crate::app::AppState;
use crate::dashboard_handlers::{
    extract::{Json, Query},
    session_helpers::require_admin,
};
use crate::provider_store::ChannelEdit;
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
};
use jiff::Timestamp;
use monoize_core::error::{AppError, AppResult};
use monoize_core::monoize_routing::MonoizeChannel;
use serde::Deserialize;
use serde_json::{Map, Value, json};

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct Version {
    expected_updated_at: Option<Timestamp>,
}

async fn save(
    state: &AppState,
    provider_id: &str,
    channel_id: Option<&str>,
    mut fields: Map<String, Value>,
) -> AppResult<Json<MonoizeChannel>> {
    let expected = fields
        .remove("expected_updated_at")
        .map(serde_json::from_value::<Option<Timestamp>>)
        .transpose()
        .map_err(|e| {
            AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                format!("expected_updated_at: {e}"),
            )
            .with_param("expected_updated_at")
        })?
        .flatten();
    let edit = match channel_id {
        Some(id) => ChannelEdit::Patch(id, fields),
        None => ChannelEdit::Create(fields),
    };
    let channel = state
        .monoize_store
        .edit_channel(provider_id, expected, edit)
        .await
        .map_err(provider_write_error)?
        .expect("save returns the written channel");
    reconcile_channels(state, std::slice::from_ref(&channel.id)).await;
    Ok(Json(channel))
}

pub(crate) async fn create(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(provider): Path<String>,
    Json(fields): Json<Map<String, Value>>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    Ok((
        StatusCode::CREATED,
        save(&state, &provider, None, fields).await?,
    ))
}

pub(crate) async fn patch(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((provider, channel)): Path<(String, String)>,
    Json(fields): Json<Map<String, Value>>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    save(&state, &provider, Some(&channel), fields).await
}

pub(crate) async fn delete(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((provider, channel)): Path<(String, String)>,
    Query(query): Query<Version>,
    body: Option<Json<Version>>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    let body_version = body.and_then(|Json(v)| v.expected_updated_at);
    if query.expected_updated_at.is_some() && body_version.is_some() {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "supply expected_updated_at in either the query string or the body, not both",
        )
        .with_param("expected_updated_at"));
    }
    state
        .monoize_store
        .edit_channel(
            &provider,
            query.expected_updated_at.or(body_version),
            ChannelEdit::Delete(&channel),
        )
        .await
        .map_err(provider_write_error)?;
    reconcile_channels(&state, &[channel]).await;
    Ok(Json(json!({"success": true})))
}
