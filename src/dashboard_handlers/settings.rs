use crate::app::AppState;
use crate::dashboard_handlers::auth::user_response_from_store;
use crate::dashboard_handlers::session_helpers::{get_current_user, require_admin};
use crate::error::{AppError, AppResult};
use crate::monoize_routing::AffinityFailbackMode;
use crate::settings::validate_extra_fields_whitelist;
use crate::transforms::TransformRuleConfig;
use crate::urp::compat::tools::ProtocolToolRules;
use crate::urp::reasoning::ReasoningBudgetTiers;
use crate::users::{ModelRedirectRule, validate_model_redirects};
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use serde::Deserialize;
use serde_json::json;
use std::sync::atomic::Ordering;

#[derive(Debug, Deserialize)]
pub struct UpdateSettingsRequest {
    pub registration_enabled: Option<bool>,
    pub captcha_enabled: Option<bool>,
    pub session_ttl_days: Option<i64>,
    pub api_key_max_per_user: Option<i64>,
    pub site_name: Option<String>,
    pub site_description: Option<String>,
    pub api_base_url: Option<String>,
    pub global_transforms: Option<Vec<TransformRuleConfig>>,
    pub global_model_redirects: Option<Vec<ModelRedirectRule>>,
    pub reasoning_suffix_map: Option<std::collections::HashMap<String, String>>,
    pub pricing_model_aliases: Option<std::collections::HashMap<String, String>>,
    pub codex_model_ids: Option<Vec<String>>,
    pub dashboard_performance_group_ids: Option<Vec<String>>,
    pub dashboard_performance_model_ids: Option<Vec<String>>,
    pub monoize_honor_rate_limit: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_present_json")]
    pub monoize_failure_classification_rules: Option<serde_json::Value>,
    pub monoize_active_probe_interval_seconds: Option<u64>,
    pub monoize_active_probe_success_threshold: Option<u32>,
    #[serde(
        default,
        deserialize_with = "crate::monoize_routing::deserialize_nullable_override"
    )]
    pub monoize_active_probe_model: Option<Option<String>>,
    pub monoize_active_probe_stream: Option<bool>,
    pub monoize_passive_failure_threshold: Option<u32>,
    pub monoize_passive_cooldown_seconds: Option<u64>,
    pub monoize_passive_window_seconds: Option<u64>,
    pub monoize_passive_rate_limit_cooldown_seconds: Option<u64>,
    pub monoize_request_timeout_ms: Option<u64>,
    pub monoize_stream_idle_timeout_ms: Option<u64>,
    pub monoize_enable_estimated_billing: Option<bool>,
    pub monoize_extra_fields_whitelist: Option<std::collections::HashMap<String, Vec<String>>>,
    pub monoize_billing_sensitive_fields: Option<Vec<String>>,
    pub monoize_protocol_tool_rules: Option<ProtocolToolRules>,
    pub monoize_reasoning_budget_tiers: Option<ReasoningBudgetTiers>,
    pub monoize_strip_cross_protocol_nested_extra: Option<bool>,
    pub monoize_request_capture_enabled: Option<bool>,
    pub monoize_request_capture_max_total_bytes: Option<u64>,
    pub monoize_mask_sensitive_info: Option<bool>,
    pub monoize_affinity_enabled: Option<bool>,
    pub monoize_affinity_idle_ttl_seconds: Option<u64>,
    pub monoize_affinity_failback_mode: Option<AffinityFailbackMode>,
    pub monoize_affinity_failback_delay_seconds: Option<u64>,
    pub allow_free_when_unpriced: Option<bool>,
    pub allow_free_when_missing_usage: Option<bool>,
    pub tool_prices: Option<serde_json::Value>,
    pub price_sync_auto_enabled: Option<bool>,
    pub price_sync_new_api_base_url: Option<String>,
    pub price_sync_new_api_token: Option<String>,
    pub recharge_public_origin: Option<String>,
}

/// SSU-27: reports the offending rule through `param` so the console can jump to its row.
fn validate_global_model_redirects(rules: &[ModelRedirectRule]) -> AppResult<()> {
    let invalid = |message: String, param: String| {
        AppError::new(StatusCode::BAD_REQUEST, "invalid_request", message).with_param(param)
    };
    if let Err(message) = validate_model_redirects(rules) {
        let Some(index) = rules
            .iter()
            .position(|rule| validate_model_redirects(std::slice::from_ref(rule)).is_err())
        else {
            return Err(invalid(message, "global_model_redirects".to_string()));
        };
        let rule = &rules[index];
        let field = if !rule.pattern.trim().is_empty() && rule.replace.trim().is_empty() {
            "replace"
        } else {
            "pattern"
        };
        return Err(invalid(
            message,
            format!("global_model_redirects[{index}].{field}"),
        ));
    }
    Ok(())
}

/// MP-Y2: read APIs never return a stored token; `""` = unset, `"__set__"` = set.
fn mask_price_sync_token(settings: &mut crate::settings::SystemSettings) {
    if !settings.price_sync_new_api_token.is_empty() {
        settings.price_sync_new_api_token = "__set__".to_string();
    }
}

pub async fn get_settings(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;

    let settings_store = &state.settings_store;

    let mut settings = settings_store
        .get_all()
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;
    mask_price_sync_token(&mut settings);

    Ok(Json(settings))
}

fn deserialize_present_json<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<serde_json::Value>, D::Error> {
    serde_json::Value::deserialize(deserializer).map(Some)
}

pub async fn update_settings(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<UpdateSettingsRequest>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    let _update_guard = state.settings_update_lock.lock().await;

    let settings_store = &state.settings_store;

    let mut settings = settings_store
        .get_all()
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;
    let affinity_settings_before = (
        settings.monoize_affinity_enabled,
        settings.monoize_affinity_idle_ttl_seconds,
        settings.monoize_affinity_failback_mode,
        settings.monoize_affinity_failback_delay_seconds,
    );
    let health_settings_before = (
        settings.monoize_passive_failure_threshold,
        settings.monoize_passive_cooldown_seconds,
        settings.monoize_passive_window_seconds,
        settings.monoize_passive_rate_limit_cooldown_seconds,
        settings.monoize_honor_rate_limit,
        settings.monoize_active_probe_interval_seconds,
        settings.monoize_active_probe_success_threshold,
        settings.monoize_active_probe_model.clone(),
        settings.monoize_active_probe_stream,
    );

    let save_classification_rules = body.monoize_failure_classification_rules.is_some();
    apply_settings_update(&mut settings, body)?;

    let mut updated = settings_store
        .update_all(&settings, save_classification_rules)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;

    let affinity_settings_after = (
        updated.monoize_affinity_enabled,
        updated.monoize_affinity_idle_ttl_seconds,
        updated.monoize_affinity_failback_mode,
        updated.monoize_affinity_failback_delay_seconds,
    );
    let health_settings_after = (
        updated.monoize_passive_failure_threshold,
        updated.monoize_passive_cooldown_seconds,
        updated.monoize_passive_window_seconds,
        updated.monoize_passive_rate_limit_cooldown_seconds,
        updated.monoize_honor_rate_limit,
        updated.monoize_active_probe_interval_seconds,
        updated.monoize_active_probe_success_threshold,
        updated.monoize_active_probe_model.clone(),
        updated.monoize_active_probe_stream,
    );
    let affinity_changed = affinity_settings_before != affinity_settings_after;
    let health_changed =
        save_classification_rules || health_settings_before != health_settings_after;
    if affinity_changed || health_changed {
        let mut health = state.channel_health.lock().await;
        publish_runtime_settings(&state, &updated, save_classification_rules).await;
        state.routing_config_revision.fetch_add(1, Ordering::AcqRel);
        if health_changed {
            health.clear();
        }
    } else {
        publish_runtime_settings(&state, &updated, false).await;
    }
    if affinity_changed {
        state.channel_affinity.lock().await.clear();
    }

    mask_price_sync_token(&mut updated);
    Ok(Json(updated))
}

pub async fn get_dashboard_stats(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    let user = get_current_user(&headers, &state).await?;

    let user_store = &state.user_store;

    let user_count =
        if user.role.can_manage_users() {
            Some(user_store.user_count().await.map_err(|e| {
                AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e)
            })?)
        } else {
            None
        };

    let my_api_keys_count = user_store
        .count_user_api_keys(&user.id)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;

    let providers_count = state
        .monoize_store
        .provider_count()
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;

    let current_user = user_response_from_store(user_store, user)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;

    Ok(Json(json!({
        "user_count": user_count,
        "my_api_keys_count": my_api_keys_count,
        "providers_count": providers_count,
        "current_user": current_user,
    })))
}

pub async fn get_config_overview(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    let providers_count = state
        .monoize_store
        .provider_count()
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;

    Ok(Json(json!({
        "server": {
            "listen": state.runtime.listen.clone(),
            "metrics_path": state.runtime.metrics_path.clone(),
        },
        "database": {
            "dsn": redact_dsn(&state.runtime.database_dsn),
        },
        "routing": {
            "providers_count": providers_count,
        }
    })))
}

pub async fn get_public_settings(State(state): State<AppState>) -> AppResult<impl IntoResponse> {
    let mut settings = state
        .settings_store
        .get_public_settings()
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;
    settings.cap_api_endpoint = settings
        .captcha_enabled
        .then(|| state.cap_verifier.public_api_endpoint().to_string());
    Ok(Json(settings))
}

/// Redact credentials from a DSN string.
/// e.g. postgres://user:password@host/db → postgres://***@host/db
pub(super) fn redact_dsn(dsn: &str) -> String {
    if let Some(at_pos) = dsn.find('@')
        && let Some(scheme_end) = dsn.find("://")
    {
        return format!("{}://***@{}", &dsn[..scheme_end], &dsn[at_pos + 1..]);
    }
    if dsn.starts_with("sqlite") {
        return dsn.to_string();
    }
    "***".to_string()
}

fn apply_settings_update(
    settings: &mut crate::settings::SystemSettings,
    body: UpdateSettingsRequest,
) -> AppResult<()> {
    if let Some(v) = body.registration_enabled {
        settings.registration_enabled = v;
    }
    if let Some(v) = body.captcha_enabled {
        settings.captcha_enabled = v;
    }
    if let Some(v) = body.session_ttl_days {
        if v <= 0 {
            return Err(AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "session_ttl_days must be positive",
            )
            .with_param("session_ttl_days"));
        }
        settings.session_ttl_days = v;
    }
    if let Some(v) = body.api_key_max_per_user {
        if v <= 0 {
            return Err(AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "api_key_max_per_user must be positive",
            )
            .with_param("api_key_max_per_user"));
        }
        settings.api_key_max_per_user = v;
    }
    if let Some(v) = body.site_name {
        settings.site_name = v;
    }
    if let Some(v) = body.site_description {
        settings.site_description = v;
    }
    if let Some(v) = body.api_base_url {
        settings.api_base_url = v;
    }
    if let Some(v) = body.global_transforms {
        settings.global_transforms = v;
    }
    if let Some(v) = body.global_model_redirects {
        validate_global_model_redirects(&v)?;
        settings.global_model_redirects = v;
    }
    if let Some(aliases) = body.pricing_model_aliases {
        crate::settings::validate_pricing_model_aliases(&aliases).map_err(|e| {
            AppError::new(StatusCode::BAD_REQUEST, "invalid_request", e)
                .with_param("pricing_model_aliases")
        })?;
        settings.pricing_model_aliases = aliases;
    }
    if let Some(v) = body.reasoning_suffix_map {
        settings.reasoning_suffix_map = v;
    }
    if let Some(v) = body.codex_model_ids {
        settings.codex_model_ids = v;
    }
    if let Some(v) = body.dashboard_performance_group_ids {
        settings.dashboard_performance_group_ids = v;
    }
    if let Some(v) = body.dashboard_performance_model_ids {
        settings.dashboard_performance_model_ids = v;
    }
    if let Some(v) = body.monoize_honor_rate_limit {
        settings.monoize_honor_rate_limit = v;
    }
    if let Some(value) = body.monoize_failure_classification_rules {
        settings.monoize_failure_classification_rules =
            crate::settings::parse_failure_classification_rules(&value).map_err(
                |(path, message)| {
                    AppError::new(StatusCode::BAD_REQUEST, "invalid_request", message)
                        .with_param(path)
                },
            )?;
    }
    if let Some(v) = body.monoize_active_probe_interval_seconds {
        settings.monoize_active_probe_interval_seconds = v.max(1);
    }
    if let Some(v) = body.monoize_active_probe_success_threshold {
        settings.monoize_active_probe_success_threshold = v.max(1);
    }
    if let Some(v) = body.monoize_active_probe_stream {
        settings.monoize_active_probe_stream = v;
    }
    if let Some(v) = body.monoize_active_probe_model {
        settings.monoize_active_probe_model = v.and_then(|s| {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        });
    }
    if let Some(v) = body.monoize_passive_failure_threshold {
        settings.monoize_passive_failure_threshold = v.max(1);
    }
    if let Some(v) = body.monoize_passive_cooldown_seconds {
        settings.monoize_passive_cooldown_seconds = v.max(1);
    }
    if let Some(v) = body.monoize_passive_window_seconds {
        settings.monoize_passive_window_seconds = v.max(1);
    }
    if let Some(v) = body.monoize_passive_rate_limit_cooldown_seconds {
        settings.monoize_passive_rate_limit_cooldown_seconds = v.max(1);
    }
    if let Some(v) = body.monoize_request_timeout_ms {
        settings.monoize_request_timeout_ms = v.max(1);
    }
    if let Some(v) = body.monoize_stream_idle_timeout_ms {
        settings.monoize_stream_idle_timeout_ms = v.max(1);
    }
    if let Some(v) = body.monoize_enable_estimated_billing {
        settings.monoize_enable_estimated_billing = v;
    }
    if let Some(v) = body.monoize_extra_fields_whitelist {
        for (protocol, entries) in &v {
            validate_extra_fields_whitelist(entries).map_err(|message| {
                AppError::new(StatusCode::BAD_REQUEST, "invalid_request", message)
                    .with_param(format!("monoize_extra_fields_whitelist.{protocol}"))
            })?;
        }
        settings.monoize_extra_fields_whitelist = v;
    }
    if let Some(fields) = body.monoize_billing_sensitive_fields {
        if fields.iter().any(|field| field.trim().is_empty()) {
            return Err(AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "billing-sensitive field names must not be empty",
            )
            .with_param("monoize_billing_sensitive_fields"));
        }
        settings.monoize_billing_sensitive_fields = fields;
    }
    if let Some(rules) = body.monoize_protocol_tool_rules {
        if [
            &rules.responses,
            &rules.messages,
            &rules.chat_completion,
            &rules.gemini,
        ]
        .into_iter()
        .flat_map(|rule| rule.exact_types.iter().chain(&rule.prefixes))
        .any(|entry| entry.trim().is_empty())
        {
            return Err(AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "tool types and prefixes must not be empty",
            )
            .with_param("monoize_protocol_tool_rules"));
        }
        settings.monoize_protocol_tool_rules = rules;
    }
    if let Some(tiers) = body.monoize_reasoning_budget_tiers {
        if !tiers.is_valid() {
            return Err(AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "reasoning budget tiers must satisfy 0 < minimal <= low <= medium <= high <= xhigh <= max",
            )
            .with_param("monoize_reasoning_budget_tiers"));
        }
        settings.monoize_reasoning_budget_tiers = tiers;
    }
    if let Some(v) = body.monoize_strip_cross_protocol_nested_extra {
        settings.monoize_strip_cross_protocol_nested_extra = v;
    }
    if let Some(v) = body.monoize_request_capture_enabled {
        settings.monoize_request_capture_enabled = v;
    }
    if let Some(v) = body.monoize_request_capture_max_total_bytes {
        settings.monoize_request_capture_max_total_bytes =
            crate::settings::clamp_request_capture_max_total_bytes(v);
    }
    if let Some(v) = body.monoize_mask_sensitive_info {
        settings.monoize_mask_sensitive_info = v;
    }
    if let Some(v) = body.monoize_affinity_enabled {
        settings.monoize_affinity_enabled = v;
    }
    if let Some(v) = body.monoize_affinity_idle_ttl_seconds {
        settings.monoize_affinity_idle_ttl_seconds = v.max(1);
    }
    if let Some(v) = body.monoize_affinity_failback_mode {
        settings.monoize_affinity_failback_mode = v;
    }
    if let Some(v) = body.monoize_affinity_failback_delay_seconds {
        settings.monoize_affinity_failback_delay_seconds = v;
    }
    if let Some(v) = body.allow_free_when_unpriced {
        settings.allow_free_when_unpriced = v;
    }
    if let Some(v) = body.allow_free_when_missing_usage {
        settings.allow_free_when_missing_usage = v;
    }
    if let Some(v) = body.tool_prices {
        crate::settings::validate_tool_prices(&v).map_err(|message| {
            AppError::new(StatusCode::BAD_REQUEST, "invalid_request", message)
                .with_param("tool_prices")
        })?;
        settings.tool_prices = v;
    }
    if let Some(v) = body.price_sync_auto_enabled {
        settings.price_sync_auto_enabled = v;
    }
    if let Some(v) = body.price_sync_new_api_base_url {
        settings.price_sync_new_api_base_url = v.trim().to_string();
    }
    // MP-Y2a: "__set__" keeps the stored token, "" clears it, else replace.
    if let Some(v) = body.price_sync_new_api_token
        && v != "__set__"
    {
        settings.price_sync_new_api_token = v;
    }
    if let Some(v) = body.recharge_public_origin {
        let trimmed = v.trim().to_string();
        crate::settings::validate_recharge_public_origin(&trimmed).map_err(|message| {
            AppError::new(StatusCode::BAD_REQUEST, "invalid_request", message)
                .with_param("recharge_public_origin")
        })?;
        settings.recharge_public_origin = trimmed;
    }
    Ok(())
}

async fn publish_runtime_settings(
    state: &AppState,
    updated: &crate::settings::SystemSettings,
    save_classification_rules: bool,
) {
    let mut rt = state.monoize_runtime.write().await;
    rt.request_timeout_ms = updated.monoize_request_timeout_ms.max(1);
    rt.stream_idle_timeout_ms = updated.monoize_stream_idle_timeout_ms.max(1);
    rt.enable_estimated_billing = updated.monoize_enable_estimated_billing;
    rt.passive_failure_count_threshold = updated.monoize_passive_failure_threshold.max(1);
    rt.passive_cooldown_seconds = updated.monoize_passive_cooldown_seconds.max(1);
    rt.passive_window_seconds = updated.monoize_passive_window_seconds.max(1);
    rt.passive_rate_limit_cooldown_seconds =
        updated.monoize_passive_rate_limit_cooldown_seconds.max(1);
    rt.honor_rate_limit = updated.monoize_honor_rate_limit;
    if save_classification_rules {
        rt.failure_classification_rules = crate::settings::CompiledFailureRules::new(
            updated.monoize_failure_classification_rules.clone(),
        );
    }
    rt.active_interval_seconds = updated.monoize_active_probe_interval_seconds.max(1);
    rt.active_success_threshold = updated.monoize_active_probe_success_threshold.max(1);
    rt.active_probe_model = updated.monoize_active_probe_model.clone();
    rt.active_probe_stream = updated.monoize_active_probe_stream;
    rt.global_transforms = updated.global_transforms.clone();
    rt.set_global_model_redirects(updated.global_model_redirects.clone())
        .expect("validated global model redirects compile");
    rt.reasoning_suffix_map = updated.reasoning_suffix_map.clone();
    rt.pricing_model_aliases = updated.pricing_model_aliases.clone();
    rt.codex_model_ids = updated.codex_model_ids.clone();
    rt.allow_free_when_unpriced = updated.allow_free_when_unpriced;
    rt.allow_free_when_missing_usage = updated.allow_free_when_missing_usage;
    rt.tool_prices = updated.tool_prices.clone();
    rt.extra_fields_whitelist = updated.monoize_extra_fields_whitelist.clone();
    rt.billing_sensitive_fields = updated.monoize_billing_sensitive_fields.clone();
    rt.protocol_tool_rules = updated.monoize_protocol_tool_rules.clone();
    rt.reasoning_budget_tiers = updated.monoize_reasoning_budget_tiers;
    rt.strip_cross_protocol_nested_extra = updated.monoize_strip_cross_protocol_nested_extra;
    rt.request_capture_enabled = updated.monoize_request_capture_enabled;
    rt.request_capture_max_total_bytes = updated.monoize_request_capture_max_total_bytes;
    rt.mask_sensitive_info = updated.monoize_mask_sensitive_info;
    rt.affinity_enabled = updated.monoize_affinity_enabled;
    rt.affinity_idle_ttl_seconds = updated.monoize_affinity_idle_ttl_seconds.max(1);
    rt.affinity_failback_mode = updated.monoize_affinity_failback_mode;
    rt.affinity_failback_delay_seconds = updated.monoize_affinity_failback_delay_seconds;
}
