use monoize_core::capture::{RequestCaptureMode, RequestCaptureRetention};
use monoize_core::monoize_routing::{
    ResponsesWsMode,
    groups::canonicalize_group_ids,
    redirects::{CompiledModelRedirectRule, ModelRedirectRule},
};
pub mod currency;
mod groups;
mod plans;
mod request_log_types;
mod request_logs;
pub(crate) mod store;

pub use groups::{CreateGroupInput, Group, GroupStoreError, ReorderGroupsInput, UpdateGroupInput};
pub use plans::{
    BillingPlan, BillingPlanInput, BillingPlanPrice, BillingPlanPriceInput,
    BillingPlanSubscription, BillingPlanUsageWindows, PlanChargeAllocation, PlanWindowUsage,
};
pub(crate) use plans::{PlanCapacity, PlanChargeRequest};
pub use request_log_types::*;
pub(crate) use request_logs::home;
pub use request_logs::{RequestLogCursor, RequestLogFilters, RequestLogSearch, RequestLogView};
pub use store::UpdateUserInput;
pub(crate) use store::{allocation_from_ledger, allocation_from_meta, plan_charge_meta};

use crate::db::DbPool;
use jiff::Timestamp;
use monoize_core::exact_decimal::Multiplier;
use monoize_core::media::MediaPolicy;
use monoize_core::transforms::TransformRuleConfig;
use monoize_core::urp::{
    capabilities::ScopedCapabilityOverride, compat::wire::DownstreamWireOptions,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UserRole {
    SuperAdmin,
    Admin,
    User,
}

impl UserRole {
    #[allow(
        clippy::should_implement_trait,
        reason = "Stored roles use an optional, not fallible, parser"
    )]
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "super_admin" => Some(Self::SuperAdmin),
            "admin" => Some(Self::Admin),
            "user" => Some(Self::User),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SuperAdmin => "super_admin",
            Self::Admin => "admin",
            Self::User => "user",
        }
    }

    pub fn can_manage_users(&self) -> bool {
        matches!(self, Self::SuperAdmin | Self::Admin)
    }

    pub fn can_manage_system(&self) -> bool {
        matches!(self, Self::SuperAdmin | Self::Admin)
    }

    pub fn can_assign_role(&self, target_role: UserRole) -> bool {
        match self {
            Self::SuperAdmin => true,
            Self::Admin => matches!(target_role, Self::User),
            Self::User => false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct User {
    pub id: String,
    pub username: String,
    #[serde(skip_serializing)]
    pub password_hash: String,
    pub role: UserRole,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_login_at: Option<Timestamp>,
    pub enabled: bool,
    /// Signed nano-dollar string balance.
    pub balance_nano_usd: String,
    /// Unlimited balance bypass flag.
    pub balance_unlimited: bool,
    /// Optional email for Gravatar display.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// When true, the user automatically inherits every public (`user_selectable`) group.
    #[serde(default = "default_true")]
    pub include_public_groups: bool,
    /// Private groups explicitly granted to this user via `user_groups`.
    #[serde(default)]
    pub group_ids: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct UserBalance {
    pub user_id: String,
    pub balance_nano_usd: i128,
    pub balance_unlimited: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BillingErrorKind {
    NotFound,
    InsufficientBalance,
    InvalidStoredBalance,
    Overflow,
    Internal,
}

#[derive(Debug, Clone)]
pub struct BillingError {
    pub kind: BillingErrorKind,
    pub message: String,
}

impl BillingError {
    pub(crate) fn new(kind: BillingErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    pub user_id: String,
    pub token: String,
    pub created_at: Timestamp,
    pub expires_at: Timestamp,
}

/// Routing group selection mode for an API key.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApiKeyGroupRoutingMode {
    /// Route across all permitted groups in global `sort_order`.
    #[default]
    Auto,
    /// Route across all permitted groups from lowest `billing_ratio` to highest.
    LowestPrice,
    /// Route only across `group_ids` intersected with current user permissions.
    Custom,
}

impl ApiKeyGroupRoutingMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::LowestPrice => "lowest_price",
            Self::Custom => "custom",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "auto" => Some(Self::Auto),
            "lowest_price" => Some(Self::LowestPrice),
            "custom" => Some(Self::Custom),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiKey {
    pub id: String,
    pub user_id: String,
    pub name: String,
    pub key_prefix: String,
    /// The full API key, stored as plaintext and used for authentication and display.
    pub key: String,
    pub created_at: Timestamp,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<Timestamp>,
    pub enabled: bool,
    #[serde(default)]
    pub sub_account_enabled: bool,
    #[serde(default)]
    pub sub_account_balance_nano: String,
    /// List of allowed model IDs (empty = all models allowed).
    #[serde(default)]
    pub model_limits: Vec<String>,
    /// List of allowed IP addresses/CIDRs (empty = any IP)
    #[serde(default)]
    pub ip_whitelist: Vec<String>,
    /// Group routing mode (`auto`, `lowest_price`, or `custom`).
    #[serde(default)]
    pub group_routing_mode: ApiKeyGroupRoutingMode,
    /// Ordered group ids used when `group_routing_mode` is `custom`.
    #[serde(default)]
    pub group_ids: Vec<String>,
    /// Maximum accepted group billing multiplier for routing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_multiplier: Option<Multiplier>,
    /// Ordered transform rules applied for this API key
    #[serde(default)]
    pub transforms: Vec<TransformRuleConfig>,
    #[serde(default)]
    pub media_policy: MediaPolicy,
    #[serde(default)]
    pub downstream_wire: DownstreamWireOptions,
    #[serde(default)]
    pub capability_overrides: Vec<ScopedCapabilityOverride>,
    #[serde(default)]
    pub model_redirects: Vec<ModelRedirectRule>,
    #[serde(skip)]
    pub(crate) compiled_model_redirects: Vec<CompiledModelRedirectRule>,
    #[serde(default = "default_true")]
    pub reasoning_envelope_enabled: bool,
    #[serde(default)]
    pub request_capture_mode: RequestCaptureMode,
    #[serde(default)]
    pub request_capture_retention: RequestCaptureRetention,
    #[serde(default)]
    pub responses_ws_mode: ResponsesWsMode,
}

/// Input for creating a new API key with extended fields
#[derive(Debug, Clone, Deserialize)]
pub struct CreateApiKeyInput {
    pub name: String,
    pub expires_in_days: Option<i64>,
    #[serde(default)]
    pub sub_account_enabled: bool,
    #[serde(default)]
    pub sub_account_balance_nano_usd: Option<String>,
    #[serde(default)]
    pub model_limits: Vec<String>,
    #[serde(default)]
    pub ip_whitelist: Vec<String>,
    #[serde(default)]
    pub group_routing_mode: ApiKeyGroupRoutingMode,
    #[serde(default)]
    pub group_ids: Vec<String>,
    #[serde(default)]
    pub max_multiplier: Option<Multiplier>,
    #[serde(default)]
    pub transforms: Vec<TransformRuleConfig>,
    #[serde(default)]
    pub media_policy: MediaPolicy,
    #[serde(default)]
    pub downstream_wire: DownstreamWireOptions,
    #[serde(default)]
    pub capability_overrides: Vec<ScopedCapabilityOverride>,
    #[serde(default)]
    pub model_redirects: Vec<ModelRedirectRule>,
    #[serde(default = "default_true")]
    pub reasoning_envelope_enabled: bool,
    #[serde(default)]
    pub request_capture_mode: RequestCaptureMode,
    #[serde(default)]
    pub request_capture_retention: RequestCaptureRetention,
    #[serde(default)]
    pub responses_ws_mode: ResponsesWsMode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegisterUserError {
    RegistrationDisabled,
    UsernameExists,
    Storage(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CreateApiKeyWithLimitError {
    LimitReached { limit: i64 },
    InvalidRequest(String),
}

#[derive(Debug, Clone, Default)]
pub struct AdminUpdateUserInput {
    pub disable_two_factor: bool,
    pub username: Option<String>,
    pub password: Option<String>,
    pub role: Option<UserRole>,
    pub enabled: Option<bool>,
    pub balance_nano_usd: Option<String>,
    /// Signed amount added to the locked balance; mutually exclusive with `balance_nano_usd`.
    pub balance_delta_nano_usd: Option<String>,
    /// Compare-and-set guard for `balance_nano_usd`.
    pub expected_balance_nano_usd: Option<String>,
    /// User-visible note stored as `meta.note` on the `admin_adjustment` ledger row.
    pub balance_note: Option<String>,
    pub balance_unlimited: Option<bool>,
    pub email: Option<Option<String>>,
    pub include_public_groups: Option<bool>,
    pub group_ids: Option<Vec<String>>,
}

/// Failure of an admin balance mutation that carries an optimistic-concurrency guard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BalanceMutationError {
    /// The locked balance differs from the caller's expected value; nothing was written.
    BalanceChanged,
    Other(String),
}

impl From<String> for BalanceMutationError {
    fn from(error: String) -> Self {
        Self::Other(error)
    }
}

fn default_true() -> bool {
    true
}

/// Returns every group a user can route through in global `sort_order`.
/// Admins access every group; standard users receive public groups (when
/// `include_public_groups` is true), explicitly granted private groups, and
/// groups included in an active subscription plan (auto-grant).
pub fn resolve_user_permitted_groups(
    user: &User,
    all_groups: &[Group],
    plan_group_ids: Option<&[String]>,
) -> Vec<Group> {
    if user.role.can_manage_users() {
        return all_groups.to_vec();
    }
    let assigned: std::collections::HashSet<&str> =
        user.group_ids.iter().map(String::as_str).collect();
    let plan: std::collections::HashSet<&str> = plan_group_ids
        .unwrap_or(&[])
        .iter()
        .map(String::as_str)
        .collect();
    all_groups
        .iter()
        .filter(|group| {
            (user.include_public_groups && group.user_selectable)
                || assigned.contains(group.id.as_str())
                || plan.contains(group.id.as_str())
        })
        .cloned()
        .collect()
}

/// Sort groups by lowest `billing_ratio` first (tie-breaking on global `sort_order`).
pub fn sort_groups_lowest_price(groups: &[Group]) -> Vec<Group> {
    let mut sorted = groups.to_vec();
    sorted.sort_by(|left, right| {
        let l = rust_decimal::Decimal::from_str_exact(&left.billing_ratio)
            .unwrap_or(rust_decimal::Decimal::MAX);
        let r = rust_decimal::Decimal::from_str_exact(&right.billing_ratio)
            .unwrap_or(rust_decimal::Decimal::MAX);
        l.cmp(&r)
            .then_with(|| left.sort_order.cmp(&right.sort_order))
    });
    sorted
}

/// Resolve the effective ordered group-id list for an API key given its owner's
/// currently permitted groups. Custom selections are intersected with current
/// permissions so revoking access takes effect immediately.
pub fn resolve_effective_groups(
    mode: ApiKeyGroupRoutingMode,
    key_group_ids: &[String],
    permitted_groups: &[Group],
) -> Vec<String> {
    match mode {
        ApiKeyGroupRoutingMode::Auto => permitted_groups.iter().map(|g| g.id.clone()).collect(),
        ApiKeyGroupRoutingMode::LowestPrice => sort_groups_lowest_price(permitted_groups)
            .into_iter()
            .map(|g| g.id)
            .collect(),
        ApiKeyGroupRoutingMode::Custom => {
            let allowed: std::collections::HashSet<&str> =
                permitted_groups.iter().map(|g| g.id.as_str()).collect();
            canonicalize_group_ids(key_group_ids)
                .into_iter()
                .filter(|id| allowed.contains(id.as_str()))
                .collect()
        }
    }
}

/// Input for updating an existing API key
#[derive(Debug, Clone, Deserialize)]
pub struct UpdateApiKeyInput {
    pub name: Option<String>,
    pub enabled: Option<bool>,
    pub sub_account_enabled: Option<bool>,
    pub sub_account_balance_nano_usd: Option<String>,
    /// Compare-and-set guard for `sub_account_balance_nano_usd`.
    pub expected_sub_account_balance_nano_usd: Option<String>,
    pub model_limits: Option<Vec<String>>,
    pub ip_whitelist: Option<Vec<String>>,
    pub group_routing_mode: Option<ApiKeyGroupRoutingMode>,
    pub group_ids: Option<Vec<String>>,
    #[serde(
        default,
        deserialize_with = "monoize_core::monoize_routing::deserialize_nullable_override"
    )]
    pub max_multiplier: Option<Option<Multiplier>>,
    pub transforms: Option<Vec<TransformRuleConfig>>,
    #[serde(default)]
    pub media_policy: Option<MediaPolicy>,
    #[serde(default)]
    pub downstream_wire: Option<DownstreamWireOptions>,
    #[serde(default)]
    pub capability_overrides: Option<Vec<ScopedCapabilityOverride>>,
    pub model_redirects: Option<Vec<ModelRedirectRule>>,
    pub reasoning_envelope_enabled: Option<bool>,
    pub request_capture_mode: Option<RequestCaptureMode>,
    pub request_capture_retention: Option<RequestCaptureRetention>,
    pub responses_ws_mode: Option<ResponsesWsMode>,
    /// `Some(None)` clears the expiry; `Some(Some(rfc3339))` sets it.
    #[serde(
        default,
        deserialize_with = "monoize_core::monoize_routing::deserialize_nullable_override"
    )]
    pub expires_at: Option<Option<String>>,
}

#[derive(Clone)]
pub struct UserStore {
    pub(crate) db: DbPool,
    pub(crate) last_used_batcher: crate::db_cache::LastUsedBatcher,
    pub(crate) request_log_batcher: std::sync::Arc<crate::db_cache::RequestLogBatcher>,
    pub(crate) api_key_cache: crate::db_cache::ApiKeyCache,
    charges: std::sync::Arc<store::ChargeQueue>,
    pub(crate) balance_cache: crate::db_cache::AccountCache<UserBalance>,
    plan_access: crate::db_cache::AccountCache<plans::PlanAccess>,
    pub(crate) plan_capacity: crate::db_cache::AccountCache<plans::PlanCapacity>,
    /// DPT-BP2: sub-account balances keyed by API-key id.
    pub(crate) sub_account_balance_cache: crate::db_cache::AccountCache<UserBalance>,
    /// DPT-RC8: `group_id -> billing_ratio` for every registry row.
    pub(crate) group_ratio_cache:
        crate::db_cache::SnapshotCache<std::collections::HashMap<String, String>>,
    pub(crate) registration_lock: std::sync::Arc<tokio::sync::Mutex<()>>,
    pub(crate) api_key_creation_lock: std::sync::Arc<tokio::sync::Mutex<()>>,
    /// Enabled custom-transform snapshot used for CJS-AKV-2 rule checks.
    /// The default handle resolves nothing, which rejects every `js:` rule
    /// for non-admin callers.
    pub(crate) custom_transforms: crate::custom_transforms::CustomTransformSnapshotHandle,
}

pub(crate) const RESERVED_INTERNAL_USER_PREFIX: &str = "_monoize_";
