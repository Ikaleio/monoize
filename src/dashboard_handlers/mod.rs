mod admin;
mod analytics_request_logs;
pub(crate) mod announcements;
mod api_keys;
mod auth;
mod billing_plans;
mod capabilities;
mod captcha;
mod custom_transforms;
mod groups;
pub(crate) mod home;
mod model_prices;
mod model_registry;
pub(crate) mod passkeys;
mod performance;
mod providers;
mod request_captures;
pub(crate) mod session_helpers;
mod settings;
pub(crate) mod two_factor;
mod users;

// A burst of historical reports must leave pool capacity for authentication,
// billing and live traffic. Wait before acquiring any database connection.
async fn report_slot() -> crate::error::AppResult<tokio::sync::SemaphorePermit<'static>> {
    static REPORTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(8);
    tokio::time::timeout(std::time::Duration::from_secs(5), REPORTS.acquire())
        .await
        .map_err(|_| report_busy())?
        .map_err(|_| report_busy())
}

fn report_busy() -> crate::error::AppError {
    crate::error::AppError::new(
        axum::http::StatusCode::TOO_MANY_REQUESTS,
        "dashboard_reports_busy",
        "Too many concurrent dashboard reports. Try again shortly.",
    )
}

// Open dashboard feeds must finish even when no further events arrive.
pub(crate) async fn wait_for_shutdown(shutdown: std::sync::Arc<std::sync::atomic::AtomicBool>) {
    while !shutdown.load(std::sync::atomic::Ordering::Acquire) {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
}

pub use admin::{get_admin_overview, get_metrics};
pub use analytics_request_logs::{
    AnalyticsQuery, RequestLogsQuery, get_dashboard_analytics, get_my_live_usage,
    list_my_request_logs, stream_request_logs,
};
pub use api_keys::{
    ApiKeyCreatedResponse, ApiKeyResponse, BatchDeleteApiKeysRequest, CreateApiKeyRequest,
    TransferToSubAccountRequest, UpdateApiKeyRequest, batch_delete_api_keys, create_api_key,
    delete_api_key, get_api_key, get_apikey_presets, list_my_api_keys, list_user_api_keys_admin,
    transfer_to_sub_account, update_api_key,
};
pub use auth::{
    AuthResponse, ChangePasswordRequest, LoginRequest, RegisterRequest, UpdateMeRequest,
    UserResponse, change_password, get_me, login, logout, register, update_me,
    user_response_from_store,
};
pub use billing_plans::{
    AssignBillingPlanRequest, BillingPlanResponse, CreateBillingPlanRequest,
    UpdateBillingPlanRequest, assign_user_billing_plan_subscription, create_billing_plan,
    delete_billing_plan, get_billing_plan_subscription, get_user_billing_plan_subscription,
    list_billing_plan_marketplace, list_billing_plans, purchase_billing_plan,
    revoke_user_billing_plan_subscription, update_billing_plan,
};
pub use capabilities::{
    delete_capability_rule, delete_model_alias, list_capability_rules, list_model_aliases,
    resolve_model_capabilities, upsert_capability_rule, upsert_model_alias,
};
pub use captcha::{create_captcha_challenge, redeem_captcha_challenge};
pub use custom_transforms::{
    CreateCustomTransformRequest, UpdateCustomTransformRequest, create_custom_transform,
    delete_custom_transform, list_custom_transform_references, list_custom_transforms,
    update_custom_transform,
};
pub use groups::{
    DashboardGroupsResponse, create_group, delete_group, list_dashboard_groups, reorder_groups,
    update_group,
};
pub use model_prices::{
    apply_price_sync, delete_model_price, estimate_model_price, list_model_prices,
    list_price_sync_runs, list_unpriced_models, preview_price_sync, save_model_price,
};
pub use model_registry::{
    delete_model_metadata, get_model_metadata, list_marketplace_models, list_model_metadata,
    sync_model_metadata_models_dev, upsert_model_metadata,
};
pub use performance::get_dashboard_performance;
pub use request_captures::{
    download_request_capture, get_request_capture, get_request_capture_text, pin_request_capture,
};

pub use providers::{
    FetchChannelModelsRequest, TestChannelRequest, create_provider, delete_provider,
    fetch_channel_models, get_provider, get_provider_presets, get_transform_registry,
    list_providers, probe_channel_websocket, reorder_providers, set_channel_enabled, test_channel,
    update_provider,
};
pub use settings::{
    UpdateSettingsRequest, get_config_overview, get_dashboard_stats, get_public_settings,
    get_settings, update_settings,
};
pub use users::{
    CreateUserRequest, UpdateUserRequest, create_user, delete_user, get_user, list_users,
    update_user,
};
