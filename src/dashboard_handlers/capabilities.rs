use super::extract::Json;
use super::session_helpers::require_admin;
use crate::app::AppState;
use crate::model_capability_store::ModelCapabilityStoreError;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use monoize_core::error::{AppError, AppResult};
use monoize_core::urp::{
    ChatDialect, Protocol,
    capabilities::{CapabilityPatch, ModelAliasRule, ModelCapabilityRule, RuleMatcher},
};
use serde::Deserialize;
use serde_json::json;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpsertCapabilityRuleRequest {
    enabled: bool,
    priority: i32,
    matcher: RuleMatcher,
    patch: CapabilityPatch,
    description: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpsertModelAliasRequest {
    enabled: bool,
    priority: i32,
    pattern: String,
    target_model: String,
    description: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResolveModelCapabilitiesRequest {
    model: String,
    /// Absent for another Monoize.
    protocol: Option<Protocol>,
    chat_dialect: Option<ChatDialect>,
    channel_overrides: Option<CapabilityPatch>,
}

fn internal_error(detail: String) -> AppError {
    AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", detail)
}

fn store_error(error: ModelCapabilityStoreError) -> AppError {
    match error {
        ModelCapabilityStoreError::Invalid(detail) => {
            AppError::new(StatusCode::BAD_REQUEST, "invalid_request", detail)
        }
        ModelCapabilityStoreError::InvalidPatch(field, message) => {
            AppError::new(StatusCode::BAD_REQUEST, "invalid_request", message)
                .with_param(format!("patch.{field}"))
        }
        ModelCapabilityStoreError::NotFound(detail) => {
            AppError::new(StatusCode::NOT_FOUND, "not_found", detail)
        }
        ModelCapabilityStoreError::Internal(detail) => internal_error(detail),
    }
}

pub async fn list_capability_rules(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    let rules = state
        .model_capability_store
        .list_merged_rules()
        .await
        .map_err(internal_error)?;
    Ok(Json(json!({ "rules": rules })))
}

pub async fn upsert_capability_rule(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<UpsertCapabilityRuleRequest>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    let rule = ModelCapabilityRule {
        id,
        enabled: body.enabled,
        priority: body.priority,
        matcher: body.matcher,
        patch: body.patch,
        description: body.description,
    };
    let view = state
        .model_capability_store
        .upsert_rule(rule)
        .await
        .map_err(store_error)?;
    Ok(Json(view))
}

pub async fn delete_capability_rule(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    state
        .model_capability_store
        .delete_rule(id)
        .await
        .map_err(store_error)?;
    Ok(Json(json!({ "success": true })))
}

pub async fn list_model_aliases(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    let aliases = state
        .model_capability_store
        .list_aliases()
        .await
        .map_err(internal_error)?;
    Ok(Json(json!({ "aliases": aliases })))
}

pub async fn upsert_model_alias(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<UpsertModelAliasRequest>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    let rule = ModelAliasRule {
        id,
        enabled: body.enabled,
        priority: body.priority,
        pattern: body.pattern,
        target_model: body.target_model,
        description: body.description,
    };
    let view = state
        .model_capability_store
        .upsert_alias(rule)
        .await
        .map_err(store_error)?;
    Ok(Json(view))
}

pub async fn delete_model_alias(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    state
        .model_capability_store
        .delete_alias(id)
        .await
        .map_err(store_error)?;
    Ok(Json(json!({ "success": true })))
}

pub async fn resolve_model_capabilities(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<ResolveModelCapabilitiesRequest>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    if let Some(patch) = &body.channel_overrides {
        patch.validate().map_err(|(field, message)| {
            AppError::new(StatusCode::BAD_REQUEST, "invalid_request", message)
                .with_param(format!("channel_overrides.{field}"))
        })?;
    }
    let catalog = state
        .model_capability_store
        .catalog()
        .await
        .map_err(internal_error)?;
    Ok(Json(catalog.resolve(
        body.protocol,
        body.chat_dialect,
        &body.model,
        body.channel_overrides.as_ref(),
    )))
}
