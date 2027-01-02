use super::extract::Json;
use crate::app::AppState;
use crate::dashboard_handlers::auth::user_response_from_store;
use crate::dashboard_handlers::session_helpers::{TokenAccess, get_current_user, require_admin};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use monoize_core::error::{AppError, AppResult};
use monoize_core::media::MediaPolicy;
use monoize_core::monoize_routing::redirects::{ModelRedirectRule, validate_model_redirects};
use monoize_core::monoize_routing::{AffinityFailbackMode, DisconnectMode};
use monoize_core::transforms::TransformRuleConfig;
use monoize_core::transforms::legacy::{lower_legacy_update, validate_capability_overrides};
use monoize_core::urp::{
    capabilities::ScopedCapabilityOverride, compat::ProtocolToolRules,
    compat::wire::DownstreamWireOptions, reasoning::ReasoningBudgetTiers,
};
use serde::Deserialize;
use serde_json::json;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateSettingsRequest {
    pub oauth: Option<crate::settings::oauth::OAuthSettings>,
    pub registration_mode: Option<crate::settings::RegistrationMode>,
    pub captcha_enabled: Option<bool>,
    pub session_ttl_days: Option<i64>,
    pub api_key_max_per_user: Option<i64>,
    pub site_name: Option<String>,
    pub site_description: Option<String>,
    #[serde(alias = "recharge_public_origin")]
    pub site_public_origin: Option<String>,
    pub cookie_secure: Option<bool>,
    pub api_base_url: Option<String>,
    pub global_transforms: Option<Vec<TransformRuleConfig>>,
    #[serde(default)]
    pub global_media_policy: Option<MediaPolicy>,
    #[serde(default)]
    pub global_downstream_wire: Option<DownstreamWireOptions>,
    #[serde(default)]
    pub global_capability_overrides: Option<Vec<ScopedCapabilityOverride>>,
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
        deserialize_with = "monoize_core::monoize_routing::deserialize_nullable_override"
    )]
    pub monoize_active_probe_model: Option<Option<String>>,
    pub monoize_active_probe_stream: Option<bool>,
    pub monoize_passive_failure_threshold: Option<u32>,
    pub monoize_passive_cooldown_seconds: Option<u64>,
    pub monoize_passive_window_seconds: Option<u64>,
    pub monoize_passive_rate_limit_cooldown_seconds: Option<u64>,
    pub monoize_request_timeout_ms: Option<u64>,
    pub monoize_stream_idle_timeout_ms: Option<u64>,
    pub monoize_disconnect_mode: Option<DisconnectMode>,
    pub monoize_protocol_tool_rules: Option<ProtocolToolRules>,
    pub monoize_reasoning_budget_tiers: Option<ReasoningBudgetTiers>,
    pub monoize_request_capture_enabled: Option<bool>,
    pub monoize_request_capture_max_total_bytes: Option<u64>,
    pub monoize_mask_sensitive_info: Option<bool>,
    pub monoize_ssrf_protection_enabled: Option<bool>,
    pub monoize_ssrf_allowlist: Option<Vec<String>>,
    pub monoize_affinity_enabled: Option<bool>,
    pub monoize_affinity_idle_ttl_seconds: Option<u64>,
    pub monoize_affinity_failback_mode: Option<AffinityFailbackMode>,
    pub monoize_affinity_failback_delay_seconds: Option<u64>,
    pub allow_free_when_unpriced: Option<bool>,
    pub allow_free_when_missing_usage: Option<bool>,
    pub tool_prices: Option<serde_json::Value>,
    pub price_sync_auto_enabled: Option<bool>,
    pub check_updates: Option<bool>,
    pub price_sync_new_api_base_url: Option<String>,
    pub price_sync_new_api_token: Option<String>,
    #[serde(flatten)]
    pub smtp: crate::settings::smtp::SmtpUpdate,
    pub email_verification_required: Option<bool>,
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
fn mask_secrets(settings: &mut crate::settings::SystemSettings) {
    settings.oauth.mask();
    settings.smtp.mask();
    if !settings.price_sync_new_api_token.is_empty() {
        settings.price_sync_new_api_token = "__set__".to_string();
    }
}

pub async fn get_settings(
    State(state): State<AppState>,
    headers: HeaderMap,
    access: Option<axum::Extension<TokenAccess>>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;

    let settings_store = &state.full_db().settings_store;

    let mut settings = settings_store
        .get_all()
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;
    mask_secrets(&mut settings);
    if TokenAccess::is_read_only(access) {
        settings.price_sync_new_api_base_url =
            super::access_tokens::public_origin(&settings.price_sync_new_api_base_url);
    }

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

    let settings_store = &state.full_db().settings_store;

    let mut settings = settings_store
        .get_all()
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;

    let save_classification_rules = body.monoize_failure_classification_rules.is_some();
    let updates_changed = body
        .check_updates
        .is_some_and(|v| v != settings.check_updates);
    apply_settings_update(&mut settings, body)?;

    let mut updated = settings_store
        .update_all(&settings, save_classification_rules)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;

    let next = crate::app::runtime_config_from_settings(&updated);
    state.apply_runtime_settings_update(next, false).await;

    if updates_changed {
        if !updated.check_updates {
            state.available_update.send_replace(None);
        }
        state.update_settings_changed.notify_one();
    }

    mask_secrets(&mut updated);
    Ok(Json(updated))
}

pub async fn get_dashboard_stats(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    let user = get_current_user(&headers, &state).await?;

    let user_store = &state.full_db().user_store;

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
    let db = state.full_db();
    let mut settings = db
        .settings_store
        .get_public_settings()
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;
    if (settings.email_verification_required || !settings.password_signup)
        && !db
            .user_store
            .has_registered_users(db.db_pool.read())
            .await
            .map_err(|error| {
                AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", error)
            })?
    {
        settings.email_verification_required = false;
        settings.password_signup = true;
    }
    settings.cap_api_endpoint = settings
        .captcha_enabled
        .then(|| state.cap_verifier.public_api_endpoint().to_string());
    Ok(Json(settings))
}

/// Redact credentials from a DSN string.
/// e.g. postgres://user:password@host/db → postgres://***@host/db
pub(super) fn redact_dsn(dsn: &str) -> String {
    let dsn = dsn.split(['?', '#']).next().unwrap_or_default();
    if let Some(at_pos) = dsn.rfind('@')
        && let Some(scheme_end) = dsn.find("://")
    {
        return format!("{}://***@{}", &dsn[..scheme_end], &dsn[at_pos + 1..]);
    }
    if dsn.starts_with("sqlite") {
        return dsn.to_string();
    }
    "***".to_string()
}

fn apply_general_settings(
    settings: &mut crate::settings::SystemSettings,
    body: &mut UpdateSettingsRequest,
) -> AppResult<()> {
    if let Some(v) = body.registration_mode {
        settings.registration_mode = v;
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
    if let Some(v) = body.site_name.take() {
        settings.site_name = v;
    }
    if let Some(v) = body.site_description.take() {
        settings.site_description = v;
    }
    if let Some(origin) = body.site_public_origin.take() {
        let origin = origin.trim();
        crate::settings::validate_site_public_origin(origin).map_err(|message| {
            AppError::new(StatusCode::BAD_REQUEST, "invalid_request", message)
                .with_param("site_public_origin")
        })?;
        settings.site_public_origin = origin.to_owned();
    }
    if let Some(secure) = body.cookie_secure {
        settings.cookie_secure = secure;
    }
    if let Some(v) = body.api_base_url.take() {
        settings.api_base_url = v;
    }
    lower_legacy_update(
        &mut body.global_transforms,
        &mut body.global_media_policy,
        &mut body.global_downstream_wire,
        &mut body.global_capability_overrides,
    )
    .map_err(|e| {
        AppError::new(StatusCode::BAD_REQUEST, "invalid_request", e).with_param("global_transforms")
    })?;
    if let Some(v) = body.global_media_policy.take() {
        settings.global_media_policy = v;
    }
    if let Some(v) = body.global_downstream_wire.take() {
        monoize_core::transforms::legacy::validate_downstream_wire(&v).map_err(|error| {
            AppError::new(StatusCode::BAD_REQUEST, "invalid_request", error)
                .with_param("global_downstream_wire")
        })?;
        settings.global_downstream_wire = v;
    }
    if let Some(v) = body.global_capability_overrides.take() {
        validate_capability_overrides(&v).map_err(|e| {
            AppError::new(StatusCode::BAD_REQUEST, "invalid_request", e)
                .with_param("global_capability_overrides")
        })?;
        settings.global_capability_overrides = v;
    }
    if let Some(v) = body.global_transforms.take() {
        settings.global_transforms = v;
    }
    if let Some(v) = body.global_model_redirects.take() {
        validate_global_model_redirects(&v)?;
        settings.global_model_redirects = v;
    }
    if let Some(aliases) = body.pricing_model_aliases.take() {
        crate::settings::validate_pricing_model_aliases(&aliases).map_err(|e| {
            AppError::new(StatusCode::BAD_REQUEST, "invalid_request", e)
                .with_param("pricing_model_aliases")
        })?;
        settings.pricing_model_aliases = aliases;
    }
    if let Some(v) = body.reasoning_suffix_map.take() {
        settings.reasoning_suffix_map = v;
    }
    if let Some(v) = body.codex_model_ids.take() {
        settings.codex_model_ids = v;
    }
    if let Some(v) = body.dashboard_performance_group_ids.take() {
        settings.dashboard_performance_group_ids = v;
    }
    if let Some(v) = body.dashboard_performance_model_ids.take() {
        settings.dashboard_performance_model_ids = v;
    }
    Ok(())
}

fn apply_routing_settings(
    settings: &mut crate::settings::SystemSettings,
    body: &mut UpdateSettingsRequest,
) -> AppResult<()> {
    if let Some(v) = body.monoize_honor_rate_limit {
        settings.monoize_honor_rate_limit = v;
    }
    if let Some(value) = body.monoize_failure_classification_rules.take() {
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
    if let Some(v) = body.monoize_active_probe_model.take() {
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
    if let Some(v) = body.monoize_disconnect_mode {
        settings.monoize_disconnect_mode = v;
    }
    if let Some(rules) = body.monoize_protocol_tool_rules.take() {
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
    Ok(())
}

fn apply_settings_update(
    settings: &mut crate::settings::SystemSettings,
    mut body: UpdateSettingsRequest,
) -> AppResult<()> {
    apply_general_settings(settings, &mut body)?;
    apply_routing_settings(settings, &mut body)?;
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
    if let Some(v) = body.monoize_ssrf_protection_enabled {
        settings.monoize_ssrf_protection_enabled = v;
    }
    if let Some(entries) = body.monoize_ssrf_allowlist.take() {
        let normalized: Vec<String> = entries
            .into_iter()
            .map(|entry| entry.trim().to_owned())
            .filter(|entry| !entry.is_empty())
            .collect();
        monoize_core::ssrf::SsrfPolicy::compile(
            settings.monoize_ssrf_protection_enabled,
            &normalized,
        )
        .map_err(|message| {
            AppError::new(StatusCode::BAD_REQUEST, "invalid_request", message)
                .with_param("monoize_ssrf_allowlist")
        })?;
        settings.monoize_ssrf_allowlist = normalized;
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
    if let Some(v) = body.check_updates {
        settings.check_updates = v;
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
    settings.apply_oauth(body.oauth)?;
    settings.smtp.apply(body.smtp)?;
    if let Some(required) = body.email_verification_required {
        settings.email_verification_required = required;
    }
    if settings.email_verification_required {
        settings.require_email()?;
    }
    Ok(())
}
