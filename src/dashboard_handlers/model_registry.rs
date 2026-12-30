use super::extract::Json;
use crate::app::AppState;
use crate::dashboard_handlers::session_helpers::{get_current_user, require_admin};
use crate::model_registry_store::{
    DbModelMetadataRecord, ModelMetadataSyncResult, UpsertModelMetadataInput,
};
use crate::users::Group;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use monoize_core::error::{AppError, AppResult};
use rust_decimal::Decimal;
use serde_json::json;
use std::collections::HashSet;

pub async fn list_model_metadata(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    let rows: Vec<DbModelMetadataRecord> =
        state
            .model_registry_store
            .list_model_metadata()
            .await
            .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;
    Ok(Json(rows))
}

pub async fn get_model_metadata(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(model_id): Path<String>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    let model_id = model_id.strip_prefix('/').unwrap_or(&model_id);
    let row = state
        .model_registry_store
        .get_model_metadata(model_id)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?
        .ok_or_else(|| {
            AppError::new(
                StatusCode::NOT_FOUND,
                "not_found",
                "model metadata not found",
            )
        })?;
    Ok(Json(row))
}

pub async fn sync_model_metadata_models_dev(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    let result: ModelMetadataSyncResult = state
        .model_registry_store
        .sync_from_models_dev(&state.http)
        .await
        .map_err(|error| {
            if error.contains("fetch_failed") || error.contains("parse_failed") {
                AppError::new(StatusCode::BAD_GATEWAY, "upstream_fetch_failed", error)
            } else {
                AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", error)
            }
        })?;
    Ok(Json(result))
}

pub async fn upsert_model_metadata(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(model_id): Path<String>,
    Json(input): Json<UpsertModelMetadataInput>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    let model_id = model_id.strip_prefix('/').unwrap_or(&model_id);
    if model_id.is_empty() {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "model_id must not be empty",
        ));
    }
    let record = state
        .model_registry_store
        .upsert_model_metadata(model_id, input)
        .await
        .map_err(|e| {
            if e.starts_with("invalid_request:") {
                AppError::new(StatusCode::BAD_REQUEST, "invalid_request", e)
            } else {
                AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e)
            }
        })?;
    Ok(Json(record))
}

pub async fn delete_model_metadata(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(model_id): Path<String>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    let model_id = model_id.strip_prefix('/').unwrap_or(&model_id);
    let deleted = state
        .model_registry_store
        .delete_model_metadata(model_id)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;
    if !deleted {
        return Err(AppError::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "model metadata not found",
        ));
    }
    Ok(Json(json!({ "success": true })))
}

/// `model-marketplace.spec.md` §3: login (any role), not admin-only. Admins
/// see every offered model at base price. Other users see only models a
/// Provider serves for one of their reachable groups (own group ∪
/// user-selectable groups), priced × the `billing_ratio` of the group that
/// would bill the row (MM-D4).
pub async fn list_marketplace_models(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    let user = get_current_user(&headers, &state).await?;
    let internal =
        |e: String| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e);
    let is_admin = user.role.can_manage_users();

    let metadata = state
        .model_registry_store
        .list_marketplace_model_metadata()
        .await
        .map_err(internal)?;
    let pricing = &state.pricing_policy().keys;
    let db = state.full_db();
    let prices = pricing
        .load(
            &db.model_price_store,
            metadata
                .iter()
                .map(|m| (m.model_id.as_str(), m.model_id.as_str())),
        )
        .await
        .map_err(internal)?;
    let groups = db.user_store.list_groups().await.map_err(internal)?;
    let plan_access = db
        .user_store
        .get_active_billing_plan_access(&user.id)
        .await
        .map_err(internal)?;
    let (plan_group_ids, plan_model_limits) = match plan_access {
        Some((g, m)) => (Some(g), m),
        None => (None, Vec::new()),
    };
    let permitted =
        crate::users::resolve_user_permitted_groups(&user, &groups, plan_group_ids.as_deref());
    let reachable: HashSet<&str> = permitted.iter().map(|group| group.id.as_str()).collect();
    let plan_allowed_models: HashSet<&str> = plan_model_limits.iter().map(String::as_str).collect();
    let ratio_of = |group: Option<&Group>| {
        group
            .and_then(|group| Decimal::from_str_exact(&group.billing_ratio).ok())
            .unwrap_or(Decimal::ONE)
    };

    let mut rows: Vec<serde_json::Value> = Vec::with_capacity(metadata.len());
    for record in metadata {
        if !is_admin
            && !plan_allowed_models.is_empty()
            && !plan_allowed_models.contains(record.model_id.as_str())
        {
            continue;
        }
        let providers = state
            .monoize_store
            .list_providers_for_model(&record.model_id)
            .await
            .map_err(|error| {
                tracing::error!(%error, "could not load marketplace routes");
                internal("model routing is unavailable".to_owned())
            })?;
        let serving: HashSet<&str> = providers
            .iter()
            .flat_map(|provider| provider.group_ids.iter().map(String::as_str))
            .collect();
        // Registry order, restricted to the groups this caller can route through.
        let model_groups: Vec<&str> = groups
            .iter()
            .filter(|group| serving.contains(group.id.as_str()))
            .filter(|group| is_admin || reachable.contains(group.id.as_str()))
            .map(|group| group.name.as_str())
            .collect();
        if !is_admin && model_groups.is_empty() {
            continue;
        }
        let ratio = if is_admin {
            Decimal::ONE
        } else {
            ratio_of(
                permitted
                    .iter()
                    .find(|group| serving.contains(group.id.as_str())),
            )
        };
        let price = prices.price(&record.model_id, &record.model_id);
        let mut value = serde_json::to_value(&record).unwrap_or_else(|_| json!({}));
        let sheet = price.and_then(|price| price.sheet()).and_then(|sheet| {
            let mut sheet = sheet.clone();
            let ratio = json!(ratio.normalize().to_string());
            crate::price_sheet::scale(&mut sheet, &ratio).ok()?;
            Some(sheet)
        });
        super::model_prices::attach_quote(&mut value, sheet.as_ref());
        value["sheet"] = json!(sheet);
        value["groups"] = json!(model_groups);
        value["price_ratio"] = json!(ratio.normalize().to_string());
        rows.push(value);
    }

    Ok(Json(rows))
}
