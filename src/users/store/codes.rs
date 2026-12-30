use super::*;
use crate::users::currency::format_nano_to_usd;
use serde::{Deserialize, Serialize};

mod admin;
mod grants;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CodeKind {
    Invite,
    Redemption,
}

impl CodeKind {
    fn table(self) -> &'static str {
        match self {
            Self::Invite => "invite_codes",
            Self::Redemption => "redemption_codes",
        }
    }

    pub(crate) fn limit(self) -> &'static str {
        match self {
            Self::Invite => "max_uses",
            Self::Redemption => "max_users",
        }
    }

    fn uses(self) -> (&'static str, &'static str) {
        match self {
            Self::Invite => ("invite_code_uses", "invite_id"),
            Self::Redemption => ("redemption_code_uses", "code_id"),
        }
    }

    fn status_sql(self) -> String {
        format!(
            "CASE WHEN enabled = 0 THEN 'disabled' \
                  WHEN expires_at <= $1 THEN 'expired' \
                  WHEN used_count >= {} THEN 'used_up' \
                  ELSE 'active' END",
            self.limit()
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CodeError {
    Invalid,
    Expired,
    Exhausted,
    AlreadyUsed,
    ActiveSubscription,
    PlanUnavailable,
    BalanceOverflow,
    LimitTooLow,
    UnknownPlan,
    UnknownGroup,
    DuplicateCode,
    NotFound,
    Storage(String),
}

impl From<sea_orm::DbErr> for CodeError {
    fn from(error: sea_orm::DbErr) -> Self {
        Self::Storage(error.to_string())
    }
}

impl From<String> for CodeError {
    fn from(error: String) -> Self {
        Self::Storage(error)
    }
}

impl From<BillingError> for CodeError {
    fn from(error: BillingError) -> Self {
        Self::Storage(error.message)
    }
}

#[derive(Serialize)]
#[serde(untagged)]
enum CodeDetails {
    Invite {
        max_uses: Option<i64>,
        group_ids: Vec<String>,
    },
    Redemption {
        max_users: i64,
        batch_id: String,
    },
}

#[derive(Serialize)]
pub(crate) struct CodeItem {
    id: String,
    code: String,
    note: String,
    #[serde(flatten)]
    details: CodeDetails,
    used_count: i64,
    expires_at: Option<String>,
    credit_nano_usd: String,
    credit_usd: String,
    plan_id: Option<String>,
    plan_name: Option<String>,
    plan_duration_seconds: Option<i64>,
    enabled: bool,
    created_by: String,
    created_at: String,
    status: String,
}

impl CodeItem {
    fn from_row(
        kind: CodeKind,
        row: &QueryResult,
        plan_name: Option<String>,
    ) -> Result<Self, CodeError> {
        let credit_nano_usd: String = row.try_get("", "credit_nano_usd")?;
        let details = match kind {
            CodeKind::Invite => CodeDetails::Invite {
                max_uses: row.try_get("", "max_uses")?,
                group_ids: invite_groups(row)?,
            },
            CodeKind::Redemption => CodeDetails::Redemption {
                max_users: row.try_get("", "max_users")?,
                batch_id: row.try_get("", "batch_id")?,
            },
        };
        Ok(Self {
            id: row.try_get("", "id")?,
            code: row.try_get("", "code")?,
            note: row.try_get("", "note")?,
            details,
            used_count: row.try_get("", "used_count")?,
            expires_at: row.try_get("", "expires_at")?,
            credit_usd: format_nano_to_usd(parse_nano_usd(&credit_nano_usd)?),
            credit_nano_usd,
            plan_id: row.try_get("", "plan_id")?,
            plan_name,
            plan_duration_seconds: row.try_get("", "plan_duration_seconds")?,
            enabled: decode_required_bool(row, "enabled")?,
            created_by: row.try_get("", "created_by")?,
            created_at: row.try_get("", "created_at")?,
            status: row.try_get("", "status")?,
        })
    }
}

fn invite_groups(row: &QueryResult) -> Result<Vec<String>, CodeError> {
    let raw: String = row.try_get("", "group_ids")?;
    Ok(parse_group_ids_json(Some(&raw), "invite_codes.group_ids")?)
}

#[derive(Serialize)]
pub(crate) struct CodePage {
    items: Vec<CodeItem>,
    total: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CodeFilter {
    pub limit: Option<i64>,
    pub offset: Option<i64>,
    pub search: Option<String>,
    pub status: Option<String>,
    pub batch_id: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct CodeUse {
    user_id: String,
    username: String,
    created_at: String,
}

pub(crate) struct NewCodes {
    pub count: usize,
    pub code: Option<String>,
    pub note: String,
    pub limit: Option<i64>,
    pub expires_at: Option<String>,
    pub credit: i128,
    pub plan_id: Option<String>,
    pub plan_duration_seconds: Option<i64>,
    pub group_ids: Vec<String>,
}

pub(crate) struct CodePatch {
    pub note: Option<String>,
    pub enabled: Option<bool>,
    pub expires_at: Option<Option<String>>,
    pub limit: Option<Option<i64>>,
}

#[derive(Serialize)]
pub(crate) struct GrantedPlan {
    pub name: String,
    pub expires_at: String,
    #[serde(skip)]
    pub group_ids: Vec<String>,
}

#[derive(Serialize)]
pub(crate) struct CodeGrant {
    credit_nano_usd: String,
    credit_usd: String,
    #[serde(skip)]
    pub group_ids: Vec<String>,
    pub plan: Option<GrantedPlan>,
    pub balance_nano_usd: String,
    balance_usd: String,
}
