use super::utils::parse_nano_usd;
use super::{
    AdminUpdateUserInput, ApiKey, BalanceMutationError, BillingError, BillingErrorKind,
    CreateApiKeyInput, CreateApiKeyWithLimitError, ModelRedirectRule, PlanChargeAllocation,
    PlanChargeRequest, RESERVED_INTERNAL_USER_PREFIX, RegisterUserError, RequestCaptureMode,
    RequestCaptureRetention, Session, UpdateApiKeyInput, User, UserBalance, UserRole, UserStore,
    canonicalize_group_ids, compile_model_redirects, validate_model_redirects,
};
use crate::exact_decimal::Multiplier;
use crate::legacy_transform_migration::{
    lower_legacy_transform_rules, lower_legacy_update, policy_column, validate_capability_overrides,
};
use crate::media::MediaPolicy;
use crate::transforms::TransformRuleConfig;
use crate::urp::capabilities::{CapabilityPatch, ScopedCapabilityOverride, SystemRoleWire};
use argon2::{
    Argon2,
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString, rand_core::OsRng},
};
use jiff::Timestamp;
use sea_orm::Value as SeaValue;
use sea_orm::{ConnectionTrait, DatabaseTransaction, QueryResult, TransactionTrait};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::sync::Arc;

const MAX_FORWARDING_API_KEY_BYTES: usize = 512;
fn validate_positive_max_multiplier(value: Option<Multiplier>) -> Result<(), String> {
    if value.is_some_and(|multiplier| !multiplier.is_positive()) {
        return Err("max_multiplier must be greater than zero".to_string());
    }
    Ok(())
}

pub(crate) fn plan_charge_meta(meta: &Value, allocation: &PlanChargeAllocation) -> Value {
    let mut object = meta.as_object().cloned().unwrap_or_default();
    object.insert(
        "charge_nano_usd".to_string(),
        Value::String(allocation.adjusted_charge_nano_usd.to_string()),
    );
    object.insert(
        "plan_covered_nano_usd".to_string(),
        Value::String(allocation.plan_covered_nano_usd.to_string()),
    );
    object.insert(
        "fallback_nano_usd".to_string(),
        Value::String(allocation.fallback_nano_usd.to_string()),
    );
    object.insert(
        "subscription_id".to_string(),
        allocation
            .subscription_id
            .as_ref()
            .map_or(Value::Null, |value| Value::String(value.clone())),
    );
    object.insert(
        "plan_id".to_string(),
        allocation
            .plan_id
            .as_ref()
            .map_or(Value::Null, |value| Value::String(value.clone())),
    );
    Value::Object(object)
}

pub(crate) fn allocation_from_ledger(raw: &str) -> Result<PlanChargeAllocation, String> {
    let meta: Value = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    allocation_from_meta(&meta)
}

pub(crate) fn allocation_from_meta(meta: &Value) -> Result<PlanChargeAllocation, String> {
    let text = |field: &str| meta.get(field).and_then(Value::as_str);
    let nano =
        |field: &str| parse_nano_usd(text(field).ok_or_else(|| format!("missing ledger {field}"))?);
    Ok(PlanChargeAllocation {
        adjusted_charge_nano_usd: nano("charge_nano_usd")?,
        plan_covered_nano_usd: nano("plan_covered_nano_usd")?,
        fallback_nano_usd: nano("fallback_nano_usd")?,
        subscription_id: text("subscription_id").map(str::to_owned),
        plan_id: text("plan_id").map(str::to_owned),
    })
}

fn api_key_batch_delete_max_ids() -> usize {
    crate::runtime_settings::current().api_key_batch_delete_max_ids
}

fn session_cleanup_interval() -> std::time::Duration {
    std::time::Duration::from_secs(
        crate::runtime_settings::current().session_cleanup_interval_seconds as u64,
    )
}

fn canonicalize_ip_whitelist(entries: &[String]) -> Result<Vec<String>, String> {
    let mut canonical = BTreeSet::new();
    for entry in entries {
        let value = entry.trim();
        if value.is_empty() {
            return Err("ip_whitelist entries must not be empty".to_string());
        }
        let normalized = if let Ok(ip) = value.parse::<IpAddr>() {
            ip.to_string()
        } else if let Ok(network) = value.parse::<ipnet::IpNet>() {
            network.to_string()
        } else {
            return Err(format!("invalid ip_whitelist entry: {value}"));
        };
        canonical.insert(normalized);
    }
    Ok(canonical.into_iter().collect())
}

const ALLOWED_API_KEY_REQUEST_TRANSFORMS: &[&str] = &[
    "prompt_inject_system",
    "image_enable_openai_generation_tool",
    "prompt_strip_anthropic_billing_header",
    "cache_anthropic_system",
    "cache_anthropic_auto",
    "cache_anthropic_tool_use",
    "cache_openai_tool_use",
    "cache_user_id",
    "cache_openai_prompt",
];

const ALLOWED_API_KEY_RESPONSE_TRANSFORMS: &[&str] =
    &["reasoning_strip_output", "reasoning_summary_heading"];

pub(crate) fn sanitize_api_key_policies(
    _media: &mut MediaPolicy,
    caps: &mut Vec<ScopedCapabilityOverride>,
    is_admin: bool,
) {
    if !is_admin {
        caps.retain(|entry| user_can_override(&entry.patch));
    }
}

// Exhaustive so new provider capabilities never become user-configurable by accident.
fn user_can_override(patch: &CapabilityPatch) -> bool {
    matches!(
        patch,
        CapabilityPatch {
            system_role_wire: None | Some(SystemRoleWire::Developer),
            merge_consecutive_roles: _,
            append_empty_user: _,
            custom_tools_lowering: _,
            tool_name_aliases: _,
            chat_think_xml_tag: _,
            extract_markdown_images: _,
            strip_orphaned_tool_calls: None,
            effort_model_suffixes: None,
            force_upstream_stream: None,
            reasoning_style: None,
            supported_efforts: None,
            disabled_thinking_wire: None,
            budget_min: None,
            budget_max: None,
            budget_can_disable: None,
            effort_budgets: None,
            sampling: None,
            rejects_forced_tool_choice_with_adaptive: None,
            default_max_tokens: None,
            supports_explicit_cache_breakpoints: None,
            requires_call_signatures: None,
            supports_media_resolution: None,
            image_output: None,
            image_sizes: None,
            extended_image_ratios: None,
            responses_image_tool_model_passthrough: None,
            stream_options_include_usage: None,
            max_tokens_field: None,
            chat_reasoning_details: None,
            chat_reasoning_path: None,
            chat_reasoning_summary_path: None,
            chat_encrypted_reasoning_path: None,
            chat_tool_call_signature_path: None,
            chat_reasoning_summary_request: None,
        }
    )
}

fn validate_api_key_policies(
    _media: Option<&MediaPolicy>,
    caps: &[ScopedCapabilityOverride],
    is_admin: bool,
) -> Result<(), String> {
    if !is_admin && caps.iter().any(|entry| !user_can_override(&entry.patch)) {
        return Err("provider capability override is not allowed for API keys".into());
    }
    validate_capability_overrides(caps)
}

#[derive(Clone, Copy)]
pub(crate) struct LockedUserBalance {
    pub(crate) balance: i128,
    pub(crate) unlimited: bool,
}

struct LockedApiKeyBalance {
    user_id: String,
    balance: i128,
    sub_account_enabled: bool,
}

pub(crate) fn is_allowed_api_key_transform(
    rule: &TransformRuleConfig,
    custom: &crate::custom_transforms::CustomTransformSnapshot,
) -> bool {
    let transform = rule.transform.as_str();
    // CJS-AKV-2: a `js:` rule is allowed only when it resolves in the enabled
    // snapshot to a user-visible transform whose scopes include api_key and
    // whose declared phases include the rule phase.
    if transform.starts_with(crate::transforms::CUSTOM_TRANSFORM_ID_PREFIX) {
        return custom.get(transform).is_some_and(|entry| {
            entry.visibility == crate::custom_transforms::CustomTransformVisibility::User
                && entry
                    .scopes
                    .contains(&crate::transforms::TransformScope::ApiKey)
                && entry.phases.contains(&rule.phase)
        });
    }
    match rule.phase {
        crate::transforms::Phase::Request => {
            ALLOWED_API_KEY_REQUEST_TRANSFORMS.contains(&transform)
        }
        crate::transforms::Phase::Response => {
            ALLOWED_API_KEY_RESPONSE_TRANSFORMS.contains(&transform)
        }
    }
}

pub(crate) fn sanitize_api_key_transforms(
    mut transforms: Vec<TransformRuleConfig>,
    is_admin: bool,
    custom: &crate::custom_transforms::CustomTransformSnapshot,
) -> Vec<TransformRuleConfig> {
    if !is_admin {
        transforms.retain(|rule| is_allowed_api_key_transform(rule, custom));
    }
    transforms
}

pub(crate) fn validate_api_key_transforms(
    transforms: &[TransformRuleConfig],
    is_admin: bool,
    custom: &crate::custom_transforms::CustomTransformSnapshot,
) -> Result<(), String> {
    if is_admin {
        return Ok(());
    }
    for rule in transforms {
        if !is_allowed_api_key_transform(rule, custom) {
            return Err(format!(
                "transform '{}' is not allowed for API keys",
                rule.transform
            ));
        }
    }
    Ok(())
}

pub(crate) fn parse_persisted_json_array<T>(raw: &str, column: &str) -> Result<Vec<T>, String>
where
    T: DeserializeOwned,
{
    serde_json::from_str(raw).map_err(|error| format!("invalid persisted {column}: {error}"))
}

/// GR-C4 stored group-id decoding: absent, null, empty string, or a serialized
/// empty array decode as `[]`; any other malformed value fails the read.
pub(crate) fn parse_group_ids_json(raw: Option<&str>, column: &str) -> Result<Vec<String>, String> {
    let Some(raw) = raw else {
        return Ok(Vec::new());
    };
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }

    let group_ids = serde_json::from_str::<Option<Vec<String>>>(raw)
        .map_err(|error| format!("invalid persisted {column}: {error}"))?
        .unwrap_or_default();
    Ok(canonicalize_group_ids(&group_ids))
}

pub(crate) fn decode_required_bool(row: &QueryResult, column: &str) -> Result<bool, String> {
    let value = row
        .try_get::<i32>("", column)
        .map_err(|error| format!("invalid persisted {column}: {error}"))?;
    match value {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(format!(
            "invalid persisted {column}: expected integer 0 or 1, got {value}"
        )),
    }
}

fn decode_request_capture_mode(row: &QueryResult) -> Result<RequestCaptureMode, String> {
    let raw = row
        .try_get::<Option<String>>("", "request_capture_mode")
        .map_err(|error| format!("invalid persisted request_capture_mode: {error}"))?;
    match raw.as_deref().map(str::trim) {
        None => Ok(RequestCaptureMode::Off),
        Some("off") => Ok(RequestCaptureMode::Off),
        Some("capture-all") => Ok(RequestCaptureMode::CaptureAll),
        Some("capture-only-abnormal") => Ok(RequestCaptureMode::CaptureOnlyAbnormal),
        Some(value) => Err(format!(
            "invalid persisted request_capture_mode: unsupported value {value:?}"
        )),
    }
}

/// TM-STORAGE-7: strict retention decode; absent/null reads as the `24h`
/// default (RCD-C5b), any other value fails the read.
fn decode_request_capture_retention(row: &QueryResult) -> Result<RequestCaptureRetention, String> {
    let raw = row
        .try_get::<Option<String>>("", "request_capture_retention")
        .map_err(|error| format!("invalid persisted request_capture_retention: {error}"))?;
    match raw.as_deref().map(str::trim) {
        None => Ok(RequestCaptureRetention::OneDay),
        Some("5m") => Ok(RequestCaptureRetention::FiveMinutes),
        Some("1h") => Ok(RequestCaptureRetention::OneHour),
        Some("24h") => Ok(RequestCaptureRetention::OneDay),
        Some("7d") => Ok(RequestCaptureRetention::SevenDays),
        Some(value) => Err(format!(
            "invalid persisted request_capture_retention: unsupported value {value:?}"
        )),
    }
}

impl UserStore {
    pub fn api_key_batch_delete_max_ids() -> usize {
        api_key_batch_delete_max_ids()
    }
}

pub(crate) fn serialize_group_ids_json(group_ids: &[String]) -> Result<String, String> {
    serde_json::to_string(&canonicalize_group_ids(group_ids)).map_err(|e| e.to_string())
}

pub(crate) const MAX_GROUP_IDS: usize = 32;

impl UserStore {
    /// Validate an already canonicalized group-id list for an API key: bounded
    /// length, every id registered, and non-admin callers restricted to groups
    /// currently permitted to the key owner.
    pub(crate) async fn validate_api_key_group_selection(
        &self,
        owner: &User,
        group_ids: &[String],
        is_admin: bool,
    ) -> Result<(), String> {
        if group_ids.len() > MAX_GROUP_IDS {
            return Err(format!("at most {MAX_GROUP_IDS} groups can be selected"));
        }
        if group_ids.is_empty() {
            return Ok(());
        }
        let groups = self.list_groups().await?;
        let plan_groups = self.get_active_billing_plan_group_ids(&owner.id).await?;
        let permitted =
            super::resolve_user_permitted_groups(owner, &groups, plan_groups.as_deref());
        let permitted_ids: std::collections::HashSet<&str> =
            permitted.iter().map(|g| g.id.as_str()).collect();
        for id in group_ids {
            let group = groups
                .iter()
                .find(|g| &g.id == id)
                .ok_or_else(|| format!("unknown group id: {id}"))?;
            if !is_admin && !permitted_ids.contains(id.as_str()) {
                return Err(format!("group is not selectable: {}", group.name));
            }
        }
        Ok(())
    }
}

mod api_key_deletion;
mod api_key_update;
mod api_keys;
mod balances;
mod charges;
mod lifecycle;
mod migration;
mod sessions;
mod sub_accounts;
mod user_groups;
mod users;

pub(crate) use balances::BillingLedgerEntry;
pub(super) use charges::ChargeQueue;
pub use users::UpdateUserInput;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn api_key_writes_do_not_grant_provider_only_options_via_legacy_rules() {
        let mut input: CreateApiKeyInput = serde_json::from_value(json!({
            "name":"test",
            "transforms":[
                {"transform":"system_to_developer_role","phase":"request"},
                {"transform":"developer_to_system_role","phase":"request"},
                {"transform":"image_resolve_urls","phase":"response","models":["vision-*"]}
            ]
        }))
        .unwrap();
        lower_legacy_transform_rules(
            &mut input.transforms,
            &mut input.media_policy,
            &mut input.downstream_wire,
            &mut input.capability_overrides,
        )
        .unwrap();
        let caps = &input.capability_overrides;
        assert!(validate_api_key_policies(Some(&input.media_policy), &caps[..1], false).is_ok());
        assert!(validate_api_key_policies(None, caps, false).is_err());
        assert!(validate_api_key_policies(Some(&input.media_policy), caps, true).is_ok());
        let patch = serde_json::from_value(json!({"default_max_tokens":4096})).unwrap();
        assert!(validate_api_key_policies(None, &[patch], false).is_err());
    }
}
