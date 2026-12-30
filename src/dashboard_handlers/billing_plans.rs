use super::extract::Json;
use crate::app::AppState;
use crate::dashboard_handlers::session_helpers::require_fundable_user;
use crate::users::currency::format_nano_to_usd;
use crate::users::{BillingPlan, BillingPlanInput, BillingPlanPatch, BillingPlanPrice};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use monoize_core::error::{AppError, AppResult};
use serde::Deserialize;
use serde_json::json;

#[derive(Debug, serde::Serialize)]
pub struct BillingPlanPriceResponse {
    pub id: String,
    pub price_nano_usd: String,
    pub price_usd: String,
    pub duration_seconds: i64,
    pub created_at: String,
}

#[derive(Debug, serde::Serialize)]
pub struct BillingPlanResponse {
    pub id: String,
    pub name: String,
    pub description: String,
    pub limit_5h_nano_usd: Option<String>,
    pub limit_24h_nano_usd: Option<String>,
    pub limit_7d_nano_usd: Option<String>,
    pub limit_30d_nano_usd: Option<String>,
    pub group_ids: Vec<String>,
    pub model_limits: Vec<String>,
    pub listed: bool,
    pub prices: Vec<BillingPlanPriceResponse>,
    pub created_at: String,
    pub updated_at: String,
}

impl From<BillingPlanPrice> for BillingPlanPriceResponse {
    fn from(price: BillingPlanPrice) -> Self {
        let nano = price
            .price_nano_usd
            .parse::<i128>()
            .expect("UserStore validates persisted plan prices");
        Self {
            id: price.id,
            price_usd: format_nano_to_usd(nano),
            price_nano_usd: price.price_nano_usd,
            duration_seconds: price.duration_seconds,
            created_at: crate::timestamps::rfc3339(price.created_at),
        }
    }
}

impl From<BillingPlan> for BillingPlanResponse {
    fn from(plan: BillingPlan) -> Self {
        Self {
            id: plan.id,
            name: plan.name,
            description: plan.description,
            limit_5h_nano_usd: plan.limit_5h_nano_usd,
            limit_24h_nano_usd: plan.limit_24h_nano_usd,
            limit_7d_nano_usd: plan.limit_7d_nano_usd,
            limit_30d_nano_usd: plan.limit_30d_nano_usd,
            group_ids: plan.group_ids,
            model_limits: plan.model_limits,
            listed: plan.listed,
            prices: plan.prices.into_iter().map(Into::into).collect(),
            created_at: crate::timestamps::rfc3339(plan.created_at),
            updated_at: crate::timestamps::rfc3339(plan.updated_at),
        }
    }
}

fn map_plan_error(error: String) -> AppError {
    match error.as_str() {
        "plan_name_exists" => AppError::new(
            StatusCode::CONFLICT,
            "plan_name_exists",
            "a billing plan with this name already exists",
        ),
        "invalid_plan_name" => AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_plan_name",
            "name must be 1–100 characters",
        )
        .with_param("name"),
        "invalid_plan_description" => AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_plan_description",
            "description must be at most 1000 characters",
        )
        .with_param("description"),
        "invalid_plan_limits" => AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_plan_limits",
            "supply at least one positive integer spending limit",
        )
        .with_param("limit_5h_nano_usd"),
        "invalid_plan_groups" => AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_plan_groups",
            "supply 1–32 existing group IDs",
        )
        .with_param("group_ids"),
        "invalid_plan_prices" => AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_plan_prices",
            "prices must have positive amounts and unique durations; listed plans require at least one price",
        )
        .with_param("prices"),
        "invalid_plan_price_duration" => AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_plan_price_duration",
            "price duration_seconds must be a positive multiple of 86400 (whole days)",
        )
        .with_param("prices"),
        "invalid_plan_duration" => AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_plan_duration",
            "duration_seconds must be a positive integer within the supported timestamp range",
        )
        .with_param("duration_seconds"),
        "not_found" => AppError::new(StatusCode::NOT_FOUND, "not_found", "plan not found"),
        "plan_not_available" => AppError::new(
            StatusCode::CONFLICT,
            "plan_not_available",
            "billing plan or price is not available",
        ),
        "active_subscription_exists" => AppError::new(
            StatusCode::CONFLICT,
            "active_subscription_exists",
            "an active billing plan subscription already exists",
        ),
        "insufficient_balance" => AppError::new(
            StatusCode::PAYMENT_REQUIRED,
            "insufficient_balance",
            "insufficient prepaid balance",
        ),
        "user_disabled" => {
            AppError::new(StatusCode::FORBIDDEN, "user_disabled", "user is disabled")
        }
        _ => AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", error),
    }
}

pub async fn list_billing_plans(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    crate::dashboard_handlers::session_helpers::require_admin(&headers, &state).await?;
    let plans = state
        .full_db()
        .user_store
        .list_billing_plans()
        .await
        .map_err(map_plan_error)?;
    Ok(Json(
        plans
            .into_iter()
            .map(BillingPlanResponse::from)
            .collect::<Vec<_>>(),
    ))
}

pub async fn list_billing_plan_marketplace(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    crate::dashboard_handlers::session_helpers::get_current_user(&headers, &state).await?;
    let plans = state
        .full_db()
        .user_store
        .list_marketplace_billing_plans()
        .await
        .map_err(map_plan_error)?;
    Ok(Json(
        plans
            .into_iter()
            .map(BillingPlanResponse::from)
            .collect::<Vec<_>>(),
    ))
}

pub async fn get_billing_plan_subscription(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    let user =
        crate::dashboard_handlers::session_helpers::get_current_user(&headers, &state).await?;
    let subscription = state
        .full_db()
        .user_store
        .get_active_billing_plan_subscription(&user.id)
        .await
        .map_err(map_plan_error)?;
    Ok(Json(subscription))
}

pub async fn create_billing_plan(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<BillingPlanInput>,
) -> AppResult<impl IntoResponse> {
    crate::dashboard_handlers::session_helpers::require_admin(&headers, &state).await?;
    match state
        .full_db()
        .user_store
        .create_billing_plan(body)
        .await
        .map_err(map_plan_error)?
    {
        Ok(plan) => Ok((StatusCode::CREATED, Json(BillingPlanResponse::from(plan)))),
        Err(error) => Err(map_plan_error(error)),
    }
}

pub async fn update_billing_plan(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(plan_id): Path<String>,
    Json(body): Json<BillingPlanPatch>,
) -> AppResult<impl IntoResponse> {
    crate::dashboard_handlers::session_helpers::require_admin(&headers, &state).await?;
    match state
        .full_db()
        .user_store
        .update_billing_plan(&plan_id, body)
        .await
        .map_err(map_plan_error)?
    {
        Ok(()) => Ok(Json(json!({ "success": true }))),
        Err(error) => Err(map_plan_error(error)),
    }
}

pub async fn delete_billing_plan(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(plan_id): Path<String>,
) -> AppResult<impl IntoResponse> {
    crate::dashboard_handlers::session_helpers::require_admin(&headers, &state).await?;
    state
        .full_db()
        .user_store
        .delete_billing_plan(&plan_id)
        .await
        .map_err(map_plan_error)?
        .map_err(|count| {
            AppError::new(
                StatusCode::CONFLICT,
                "plan_used_by_codes",
                format!("{count} active code(s) grant this plan. Disable or delete them first."),
            )
        })?;
    Ok(Json(json!({ "success": true })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PurchaseBillingPlanRequest {
    pub price_id: String,
}

pub async fn purchase_billing_plan(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(plan_id): Path<String>,
    Json(body): Json<PurchaseBillingPlanRequest>,
) -> AppResult<impl IntoResponse> {
    let user =
        crate::dashboard_handlers::session_helpers::get_current_user(&headers, &state).await?;
    match state
        .full_db()
        .user_store
        .purchase_billing_plan(&user.id, &plan_id, &body.price_id)
        .await
        .map_err(map_plan_error)?
    {
        Ok(subscription) => Ok((StatusCode::CREATED, Json(subscription))),
        Err(error) => Err(map_plan_error(error)),
    }
}

pub async fn get_user_billing_plan_subscription(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
) -> AppResult<impl IntoResponse> {
    let current_user =
        crate::dashboard_handlers::session_helpers::require_admin(&headers, &state).await?;
    require_fundable_user(&state, &current_user, &user_id).await?;
    let subscription = state
        .full_db()
        .user_store
        .get_active_billing_plan_subscription(&user_id)
        .await
        .map_err(map_plan_error)?;
    Ok(Json(subscription))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssignBillingPlanRequest {
    pub plan_id: String,
    pub duration_seconds: i64,
}

pub async fn assign_user_billing_plan_subscription(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
    Json(body): Json<AssignBillingPlanRequest>,
) -> AppResult<impl IntoResponse> {
    let current_user =
        crate::dashboard_handlers::session_helpers::require_admin(&headers, &state).await?;
    require_fundable_user(&state, &current_user, &user_id).await?;
    match state
        .full_db()
        .user_store
        .assign_billing_plan_subscription(&user_id, &body.plan_id, body.duration_seconds)
        .await
        .map_err(map_plan_error)?
    {
        Ok(subscription) => Ok((StatusCode::CREATED, Json(subscription))),
        Err(error) => Err(map_plan_error(error)),
    }
}

pub async fn revoke_user_billing_plan_subscription(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
) -> AppResult<impl IntoResponse> {
    let current_user =
        crate::dashboard_handlers::session_helpers::require_admin(&headers, &state).await?;
    require_fundable_user(&state, &current_user, &user_id).await?;
    match state
        .full_db()
        .user_store
        .revoke_billing_plan_subscription(&user_id)
        .await
        .map_err(map_plan_error)?
    {
        Ok(()) => Ok(Json(json!({ "success": true }))),
        Err(error) => Err(map_plan_error(error)),
    }
}
