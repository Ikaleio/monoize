mod probes;
pub(super) mod runtime;

use crate::app::AppState;
use crate::dashboard_handlers::session_helpers::require_admin;
use crate::error::{AppError, AppResult};
use crate::model_price_store::PricingKeys;
use crate::monoize_routing::{
    CreateMonoizeChannelInput, CreateMonoizeProviderInput, MonoizeProvider, ReorderProvidersInput,
    UpdateMonoizeProviderInput, validate_channel_options,
};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use runtime::{
    HealthSnapshot, ProviderModelRuntimeStatus, advance_routing_config_revision,
    apply_provider_runtime, build_provider_model_runtime_statuses, provider_with_runtime,
    prune_provider_channel_affinity,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub use probes::{
    FetchChannelModelsRequest, TestChannelRequest, fetch_channel_models, probe_channel_websocket,
    test_channel,
};

fn provider_pricing_model<'a>(
    logical_model: &'a str,
    model_entry: &'a crate::monoize_routing::MonoizeModelEntry,
) -> &'a str {
    model_entry
        .redirect
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or(logical_model)
}

pub async fn list_providers(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;

    let providers = state
        .monoize_store
        .list_providers()
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;
    let live_usage = state
        .user_store
        .get_providers_live_usage()
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;

    let keys = PricingKeys::from(state.monoize_runtime.read().await.as_ref());
    let routes = providers
        .iter()
        .flat_map(|p| &p.channels)
        .flat_map(|channel| {
            channel
                .models
                .iter()
                .map(|(logical, entry)| (provider_pricing_model(logical, entry), logical.as_str()))
        })
        .collect::<Vec<_>>();
    let prices = keys
        .load(&state.model_price_store, routes.into_iter())
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;

    let health = HealthSnapshot::capture(&state, &providers).await;
    let mut out = Vec::with_capacity(providers.len());
    for mut provider in providers {
        apply_provider_runtime(&mut provider, &health);
        let mut unpriced_model_ids = Vec::new();
        let mut unpriced_entries = HashSet::new();
        for channel in &provider.channels {
            for (logical_model, model_entry) in &channel.models {
                let has_pricing = prices.has_price(
                    provider_pricing_model(logical_model, model_entry),
                    logical_model,
                );
                if !has_pricing {
                    unpriced_model_ids.push(logical_model.clone());
                    unpriced_entries.insert((channel.id.as_str(), logical_model.as_str()));
                }
            }
        }
        unpriced_model_ids.sort();
        unpriced_model_ids.dedup();
        let model_runtime_statuses =
            build_provider_model_runtime_statuses(&provider, &unpriced_entries, &health);
        let usage = live_usage.get(&provider.id).copied().unwrap_or_default();
        out.push(ProviderListEntry {
            provider,
            live_usage: json!({
                "window_seconds": crate::users::LIVE_USAGE_WINDOW_SECONDS,
                "rpm": usage.rpm,
                "tpm": usage.tpm,
            }),
            unpriced_model_count: unpriced_model_ids.len(),
            unpriced_model_ids,
            model_runtime_statuses,
        });
    }

    Ok(Json(out))
}

/// One `list_providers` entry: the provider plus its live usage and pricing state.
#[derive(Serialize)]
struct ProviderListEntry {
    #[serde(flatten)]
    provider: MonoizeProvider,
    live_usage: Value,
    unpriced_model_count: usize,
    unpriced_model_ids: Vec<String>,
    model_runtime_statuses: Vec<ProviderModelRuntimeStatus>,
}

pub async fn get_provider(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(provider_id): Path<String>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;

    let provider = state
        .monoize_store
        .get_provider(&provider_id)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?
        .ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "not_found", "provider not found"))?;

    Ok(Json(provider_with_runtime(&state, provider).await))
}

fn validate_channel_proxy_urls(channels: &[CreateMonoizeChannelInput]) -> AppResult<()> {
    for (index, channel) in channels.iter().enumerate() {
        if let Some(url) = channel
            .proxy_url
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            && let Err(detail) = crate::node_config::parse_channel_proxy_url(url)
        {
            return Err(
                AppError::new(StatusCode::BAD_REQUEST, "invalid_request", detail)
                    .with_param(format!("channels[{index}].proxy_url")),
            );
        }
    }
    Ok(())
}

/// CP-INV-16a: reports the first offending Channel through `param`.
fn validate_channel_protocols(channels: &[CreateMonoizeChannelInput]) -> AppResult<()> {
    for (index, channel) in channels.iter().enumerate() {
        crate::monoize_routing::channel_chat_dialect(channel).map_err(|message| {
            AppError::new(StatusCode::BAD_REQUEST, "invalid_request", message)
                .with_param(format!("channels[{index}].chat_dialect"))
        })?;
        validate_channel_options(index, channel).map_err(|(param, message)| {
            AppError::new(StatusCode::BAD_REQUEST, "invalid_request", message).with_param(param)
        })?;
    }
    Ok(())
}

pub async fn create_provider(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<CreateMonoizeProviderInput>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    validate_channel_proxy_urls(&body.channels)?;
    validate_channel_protocols(&body.channels)?;

    let provider = state
        .monoize_store
        .create_provider(body)
        .await
        .map_err(|e| AppError::new(StatusCode::BAD_REQUEST, "invalid_request", e))?;

    reconcile_channels(&state, &[]).await;

    Ok((
        StatusCode::CREATED,
        Json(provider_with_runtime(&state, provider).await),
    ))
}

/// Both write paths invalidate the routing catalog in the store transaction's
/// caller. Only changed Channels lose health and bindings after commit.
async fn reconcile_channels(state: &AppState, changed: &[String]) {
    advance_routing_config_revision(state, changed).await;
    prune_provider_channel_affinity(state, changed).await;
    state.refresh_responses_ws_pool().await;
}

fn affected_channels(before: &MonoizeProvider, after: &MonoizeProvider) -> Vec<String> {
    let provider_changed = before.enabled != after.enabled
        || before.circuit_breaker_enabled != after.circuit_breaker_enabled
        || before.per_model_circuit_break != after.per_model_circuit_break
        || before.honor_rate_limit_override != after.honor_rate_limit_override
        || before.active_probe_interval_seconds_override
            != after.active_probe_interval_seconds_override
        || before.active_probe_success_threshold_override
            != after.active_probe_success_threshold_override
        || before.active_probe_model_override != after.active_probe_model_override
        || before.active_probe_stream_override != after.active_probe_stream_override;
    let mut previous: HashMap<_, _> = before.channels.iter().map(|c| (c.id.as_str(), c)).collect();
    let mut changed = Vec::new();
    for channel in &after.channels {
        let old = previous.remove(channel.id.as_str());
        if provider_changed || old != Some(channel) {
            changed.push(channel.id.clone());
        }
    }
    changed.extend(previous.into_keys().map(str::to_owned));
    changed
}

fn provider_write_error(error: String) -> AppError {
    if error == crate::monoize_routing::MonoizeRoutingStore::PROVIDER_CONFLICT {
        AppError::new(
            StatusCode::CONFLICT,
            "provider_conflict",
            "Provider or channels changed since they were read; refresh before saving",
        )
        .with_param("expected_updated_at")
    } else if error.contains("not found") {
        AppError::new(StatusCode::NOT_FOUND, "not_found", error)
    } else {
        AppError::new(StatusCode::BAD_REQUEST, "invalid_request", error)
    }
}

pub async fn update_provider(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(provider_id): Path<String>,
    Json(body): Json<UpdateMonoizeProviderInput>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    if let Some(channels) = body.channels.as_ref() {
        validate_channel_proxy_urls(channels)?;
        validate_channel_protocols(channels)?;
    }

    let (previous, provider) = state
        .monoize_store
        .update_provider(&provider_id, body)
        .await
        .map_err(provider_write_error)?;
    let changed = affected_channels(&previous, &provider);
    if changed.is_empty() {
        advance_routing_config_revision(&state, &[]).await;
        if previous.request_timeout_ms_override != provider.request_timeout_ms_override {
            state.refresh_responses_ws_pool().await;
        }
    } else {
        reconcile_channels(&state, &changed).await;
    }

    Ok(Json(provider_with_runtime(&state, provider).await))
}

pub async fn delete_provider(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(provider_id): Path<String>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;

    let existing_provider = state
        .monoize_store
        .get_provider(&provider_id)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?
        .ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "not_found", "provider not found"))?;

    state
        .monoize_store
        .delete_provider(&provider_id)
        .await
        .map_err(|e| {
            if e.contains("not found") {
                AppError::new(StatusCode::NOT_FOUND, "not_found", e)
            } else {
                AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e)
            }
        })?;

    let removed_channel_ids: Vec<String> = existing_provider
        .channels
        .iter()
        .map(|ch| ch.id.clone())
        .collect();
    reconcile_channels(&state, &removed_channel_ids).await;

    Ok(Json(json!({ "success": true })))
}

pub async fn reorder_providers(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<ReorderProvidersInput>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;

    let updated_at = state
        .monoize_store
        .reorder_providers(body)
        .await
        .map_err(provider_write_error)?;

    advance_routing_config_revision(&state, &[]).await;
    // A priority change does not alter any physical WebSocket transport.
    Ok(Json(json!({
        "success": true,
        "updated_at": updated_at.map(crate::timestamps::rfc3339),
    })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetChannelEnabledRequest {
    pub enabled: bool,
    pub expected_updated_at: Option<jiff::Timestamp>,
}

/// CM-CH-EN-1: immediate Channel enable/disable from the Provider list.
pub async fn set_channel_enabled(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((provider_id, channel_id)): Path<(String, String)>,
    Json(body): Json<SetChannelEnabledRequest>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;

    let (provider, changed) = state
        .monoize_store
        .set_channel_enabled(
            &provider_id,
            &channel_id,
            body.enabled,
            body.expected_updated_at,
        )
        .await
        .map_err(provider_write_error)?
        .ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "not_found", "channel not found"))?;
    if changed {
        reconcile_channels(&state, &[channel_id]).await;
    }
    Ok(Json(provider_with_runtime(&state, provider).await))
}

pub async fn get_transform_registry(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;

    let mut items: Vec<Value> = state
        .transform_registry
        .values()
        .map(|transform| {
            let mut supported_scopes = transform.supported_scopes().to_vec();
            if !supported_scopes
                .iter()
                .any(|scope| matches!(scope, crate::transforms::TransformScope::Global))
            {
                supported_scopes.push(crate::transforms::TransformScope::Global);
            }
            json!({
                "type_id": transform.type_id(),
                "name": localized_text_object(transform.display_name()),
                "description": localized_text_object(transform.display_description()),
                "supported_phases": transform.supported_phases(),
                "supported_scopes": supported_scopes,
                "config_schema": transform.config_schema(),
            })
        })
        .collect();

    // CJS-REG-1 + SAC-1: admin session already required; list every enabled
    // custom transform. Visibility is returned (CJS-REG-2) and enforced at
    // API-key validate/sanitize (CJS-AKV-2), not here.
    let snapshot = state.custom_transform_store.snapshot();
    for entry in snapshot.values() {
        items.push(json!({
            "type_id": entry.id,
            "name": { "en": entry.name, "zh": entry.name },
            "description": { "en": entry.description, "zh": entry.description },
            "supported_phases": entry.phases,
            "supported_scopes": entry.scopes,
            "config_schema": entry
                .config_schema
                .clone()
                .unwrap_or_else(crate::custom_transforms::default_config_schema),
            "custom": true,
            "visibility": entry.visibility,
        }));
    }

    items.sort_by(|a, b| a["type_id"].as_str().cmp(&b["type_id"].as_str()));
    Ok(Json(items))
}

fn localized_text_object(entries: crate::transforms::LocalizedText) -> Value {
    let mut map = serde_json::Map::new();
    for (language, text) in entries {
        map.insert((*language).to_string(), Value::String((*text).to_string()));
    }
    Value::Object(map)
}

pub async fn get_provider_presets(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    Ok(Json(crate::presets::provider_presets()))
}
