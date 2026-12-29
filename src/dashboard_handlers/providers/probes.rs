use crate::{app::AppState, dashboard_handlers::session_helpers::require_admin};
use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
};
pub use monoize_core::monoize_routing::probes::{FetchChannelModelsRequest, TestChannelRequest};
use monoize_core::{
    error::{AppError, AppResult},
    monoize_routing::{
        MonoizeChannel, MonoizeProvider,
        probes::{self, ProbeChannelWebsocketRequest},
    },
};
use std::sync::atomic::Ordering;
pub async fn fetch_channel_models(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<FetchChannelModelsRequest>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;

    let base_url = body.base_url.trim();
    if base_url.is_empty() {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_input",
            "base_url is required",
        ));
    }
    let stored =
        resolve_stored_provider_channel(&state, &body.provider_id, &body.channel_id).await?;
    let stored_channel = stored.as_ref().map(|(_, channel)| channel);
    probes::fetch_channel_models(&state.gateway.http_clients, body, stored_channel).await
}
pub async fn probe_channel_websocket(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<ProbeChannelWebsocketRequest>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    let stored =
        resolve_stored_provider_channel(&state, &body.provider_id, &body.channel_id).await?;
    let timeout = state
        .gateway
        .monoize_runtime
        .read()
        .await
        .request_timeout_ms;
    probes::probe_channel_websocket(
        &state.gateway.http_clients,
        timeout,
        body,
        stored.as_ref().map(|(p, c)| (p, c)),
    )
    .await
}
async fn resolve_stored_provider_channel(
    state: &AppState,
    provider_id: &Option<String>,
    channel_id: &Option<String>,
) -> AppResult<Option<(MonoizeProvider, MonoizeChannel)>> {
    let provider_id = provider_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let channel_id = channel_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let (Some(provider_id), Some(channel_id)) = (provider_id, channel_id) else {
        return Ok(None);
    };
    let provider = state
        .monoize_store
        .get_provider(provider_id)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;
    let Some(provider) = provider else {
        return Ok(None);
    };
    let Some(index) = provider
        .channels
        .iter()
        .position(|channel| channel.id == channel_id)
    else {
        return Ok(None);
    };
    let channel = provider.channels[index].clone();
    Ok(Some((provider, channel)))
}

pub async fn test_channel(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((provider_id, channel_id)): Path<(String, String)>,
    body: Option<Json<TestChannelRequest>>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    let routing_config_revision = state
        .gateway
        .routing_config_revision
        .load(Ordering::Acquire);

    let provider = state
        .monoize_store
        .get_provider(&provider_id)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?
        .ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "not_found", "provider not found"))?;

    probes::test_channel(
        &state.gateway,
        &provider,
        &channel_id,
        body,
        routing_config_revision,
    )
    .await
}
