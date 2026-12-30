use super::extract::{Json, Query};
use super::session_helpers::{TokenAccess, get_current_user, require_admin};
use crate::app::AppState;
use crate::users::currency::{parse_nano_usd, parse_usd_to_nano};
use crate::users::store::MAX_GROUP_IDS;
use crate::users::store::codes::{CodeError, CodeFilter, CodeKind, CodePatch, NewCodes};
use axum::Router;
use axum::extract::{Extension, Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{get, post, put};
use jiff::{SignedDuration, Timestamp};
use monoize_core::error::{AppError, AppResult};
use monoize_core::monoize_routing::{
    deserialize_nullable_override, groups::canonicalize_group_ids,
};
use serde::Deserialize;
use serde_json::json;

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .nest("/dashboard/invite-codes", collection(CodeKind::Invite))
        .nest(
            "/dashboard/redemption-codes",
            collection(CodeKind::Redemption),
        )
        .route("/dashboard/redemptions", post(redeem))
}

fn collection(kind: CodeKind) -> Router<AppState> {
    Router::new()
        .route("/", get(list).post(create))
        .route("/{id}", put(update).delete(delete))
        .route("/{id}/uses", get(uses))
        .route("/batch-delete", post(batch_delete))
        .layer(Extension(kind))
}

fn invalid(field: &str, message: &str) -> AppError {
    AppError::new(StatusCode::BAD_REQUEST, "invalid_request", message).with_param(field)
}

fn code_error(kind: CodeKind, error: CodeError) -> AppError {
    use CodeError::*;
    use StatusCode as S;
    match error {
        Invalid if kind == CodeKind::Invite => AppError::new(
            S::BAD_REQUEST,
            "invite_invalid",
            "The invite code is invalid or disabled.",
        ),
        Expired if kind == CodeKind::Invite => AppError::new(
            S::BAD_REQUEST,
            "invite_expired",
            "The invite code has expired.",
        ),
        Exhausted if kind == CodeKind::Invite => AppError::new(
            S::BAD_REQUEST,
            "invite_exhausted",
            "The invite code has no uses left.",
        ),
        Invalid => AppError::new(
            S::NOT_FOUND,
            "redemption_invalid",
            "The redemption code is invalid or disabled.",
        ),
        Expired => AppError::new(S::CONFLICT, "redemption_expired", "The code has expired."),
        Exhausted => AppError::new(
            S::CONFLICT,
            "redemption_exhausted",
            "The code has no uses left.",
        ),
        AlreadyUsed => AppError::new(
            S::CONFLICT,
            "redemption_already_used",
            "You have already redeemed this code.",
        ),
        ActiveSubscription => AppError::new(
            S::CONFLICT,
            "active_subscription_exists",
            "You already have an active plan. The code was not used.",
        ),
        PlanUnavailable => AppError::new(
            S::CONFLICT,
            "plan_not_available",
            "The plan granted by this code is no longer available.",
        ),
        BalanceOverflow => AppError::new(
            S::CONFLICT,
            "balance_overflow",
            "This credit would exceed the maximum balance.",
        ),
        LimitTooLow => invalid(
            kind.limit(),
            "The limit cannot be less than the number of uses.",
        ),
        UnknownPlan => invalid("plan_id", "The selected plan does not exist."),
        UnknownGroup => invalid("group_ids", "A selected group does not exist."),
        DuplicateCode => AppError::new(S::CONFLICT, "code_exists", "This code already exists.")
            .with_param("code"),
        NotFound => AppError::new(S::NOT_FOUND, "not_found", "Code not found."),
        // Database diagnostics may include bound values, including the code itself.
        Storage(_) => AppError::new(
            S::INTERNAL_SERVER_ERROR,
            "internal_error",
            "Could not complete the code operation.",
        ),
    }
}

pub(super) fn invite_error(error: CodeError) -> AppError {
    code_error(CodeKind::Invite, error).with_param("invite_code")
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RedeemRequest {
    code: String,
}

async fn redeem(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<RedeemRequest>,
) -> AppResult<impl IntoResponse> {
    let user = get_current_user(&headers, &state).await?;
    let grant = state
        .full_db()
        .user_store
        .redeem_code(&user, &body.code)
        .await
        .map_err(|err| code_error(CodeKind::Redemption, err).with_param("code"))?;
    Ok(Json(grant))
}

async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
    Extension(kind): Extension<CodeKind>,
    access: Option<Extension<TokenAccess>>,
    Query(filter): Query<CodeFilter>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    if TokenAccess::is_read_only(access) {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "token_not_allowed",
            "codes can be redeemed by anyone who reads them; list them with a writable access token or in the dashboard",
        ));
    }
    if filter.limit.is_some_and(|n| !(1..=1000).contains(&n)) {
        return Err(invalid("limit", "limit must be between 1 and 1000."));
    }
    if filter.offset.is_some_and(|n| n < 0) {
        return Err(invalid("offset", "offset must be non-negative."));
    }
    if let Some(status) = filter.status.as_deref()
        && !matches!(status, "active" | "used_up" | "expired" | "disabled")
    {
        return Err(invalid(
            "status",
            "status must be active, used_up, expired or disabled.",
        ));
    }
    if kind == CodeKind::Invite && filter.batch_id.is_some() {
        return Err(invalid(
            "batch_id",
            "Only redemption codes have a batch_id.",
        ));
    }
    let page = state
        .full_db()
        .user_store
        .list_codes(kind, filter)
        .await
        .map_err(|err| code_error(kind, err))?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(page)))
}

// Bound the text replicated across a batch of up to 1,000 rows.
fn checked_note(note: Option<String>) -> AppResult<Option<String>> {
    if note.as_ref().is_some_and(|s| s.chars().nth(1000).is_some()) {
        return Err(invalid(
            "note",
            "The note must contain at most 1000 characters.",
        ));
    }
    Ok(note)
}

fn expiry(value: String) -> AppResult<String> {
    crate::timestamps::parse(&value)
        .map(crate::timestamps::rfc3339)
        .map_err(|_| invalid("expires_at", "expires_at must be an RFC 3339 timestamp."))
}

fn checked_limit(
    kind: CodeKind,
    max_uses: Option<Option<i64>>,
    max_users: Option<Option<i64>>,
) -> AppResult<Option<Option<i64>>> {
    let limit = match kind {
        CodeKind::Invite if max_users.is_some() => {
            return Err(invalid("max_users", "Use max_uses for invite codes."));
        }
        CodeKind::Redemption if max_uses.is_some() => {
            return Err(invalid("max_uses", "Use max_users for redemption codes."));
        }
        CodeKind::Invite => max_uses,
        CodeKind::Redemption => max_users,
    };
    if limit.flatten().is_some_and(|v| v < 1)
        || (kind == CodeKind::Redemption && limit == Some(None))
    {
        return Err(invalid(
            kind.limit(),
            "The usage limit must be a positive integer.",
        ));
    }
    Ok(limit)
}

fn checked_credit(usd: Option<&str>, nano: Option<&str>) -> AppResult<i128> {
    let (value, field) = match (usd, nano) {
        (None, None) => return Ok(0),
        (Some(_), Some(_)) => {
            return Err(invalid(
                "credit_usd",
                "Use either credit_usd or credit_nano_usd, not both.",
            ));
        }
        (Some(usd), None) => {
            if usd
                .trim()
                .split_once('.')
                .is_some_and(|(_, frac)| frac.len() > 9)
            {
                return Err(invalid(
                    "credit_usd",
                    "credit_usd supports up to 9 decimal places.",
                ));
            }
            (parse_usd_to_nano(usd), "credit_usd")
        }
        (None, Some(nano)) => (parse_nano_usd(nano), "credit_nano_usd"),
    };
    value
        .ok()
        .filter(|v| *v >= 0)
        .ok_or_else(|| invalid(field, "Credit must be a non-negative amount."))
}

const MAX_PLAN_DURATION_SECONDS: i64 = 100 * 365 * 86_400;

fn custom_code(raw: String, count: usize) -> AppResult<String> {
    if count != 1 {
        return Err(invalid("count", "A custom code requires count = 1."));
    }
    let code = raw.trim().to_ascii_uppercase();
    if !(8..=64).contains(&code.len())
        || !code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        || code.bytes().all(|b| b == b'-')
    {
        return Err(invalid(
            "code",
            "Use 8 to 64 letters A-Z, digits, underscores or dashes.",
        ));
    }
    Ok(code)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateRequest {
    count: Option<usize>,
    code: Option<String>,
    note: Option<String>,
    #[serde(default, deserialize_with = "deserialize_nullable_override")]
    max_uses: Option<Option<i64>>,
    #[serde(default, deserialize_with = "deserialize_nullable_override")]
    max_users: Option<Option<i64>>,
    expires_at: Option<String>,
    credit_usd: Option<String>,
    credit_nano_usd: Option<String>,
    plan_id: Option<String>,
    plan_duration_seconds: Option<i64>,
    group_ids: Option<Vec<String>>,
}

impl CreateRequest {
    fn validate(self, kind: CodeKind) -> AppResult<NewCodes> {
        let count = self.count.unwrap_or(1);
        if !(1..=1000).contains(&count) {
            return Err(invalid("count", "count must be between 1 and 1000."));
        }
        let code = self.code.map(|raw| custom_code(raw, count)).transpose()?;
        let credit = checked_credit(self.credit_usd.as_deref(), self.credit_nano_usd.as_deref())?;
        let limit = checked_limit(kind, self.max_uses, self.max_users)?;
        if self.plan_id.is_some() != self.plan_duration_seconds.is_some() {
            return Err(invalid(
                "plan_duration_seconds",
                "Set plan_id and plan_duration_seconds together.",
            ));
        }
        if let Some(seconds) = self.plan_duration_seconds
            && (!(1..=MAX_PLAN_DURATION_SECONDS).contains(&seconds)
                || Timestamp::now()
                    .checked_add(SignedDuration::from_secs(seconds))
                    .is_err())
        {
            return Err(invalid(
                "plan_duration_seconds",
                "Use a positive duration up to 100 years (3153600000 seconds).",
            ));
        }
        if kind == CodeKind::Redemption {
            if self.group_ids.is_some() {
                return Err(invalid("group_ids", "Only invite codes can grant groups."));
            }
            if credit == 0 && self.plan_id.is_none() {
                return Err(invalid(
                    "credit_usd",
                    "A redemption code must grant credit or a plan.",
                ));
            }
        }
        let groups = self.group_ids.unwrap_or_default();
        if groups.len() > MAX_GROUP_IDS || groups.iter().any(|id| id.trim().is_empty()) {
            return Err(invalid("group_ids", "Use at most 32 nonempty group IDs."));
        }
        Ok(NewCodes {
            count,
            code,
            note: checked_note(self.note)?.unwrap_or_default(),
            limit: match kind {
                CodeKind::Invite => limit.flatten(),
                CodeKind::Redemption => Some(limit.flatten().unwrap_or(1)),
            },
            expires_at: self.expires_at.map(expiry).transpose()?,
            credit,
            plan_id: self.plan_id,
            plan_duration_seconds: self.plan_duration_seconds,
            group_ids: canonicalize_group_ids(&groups),
        })
    }
}

async fn create(
    State(state): State<AppState>,
    headers: HeaderMap,
    Extension(kind): Extension<CodeKind>,
    Json(body): Json<CreateRequest>,
) -> AppResult<impl IntoResponse> {
    let admin = require_admin(&headers, &state).await?;
    let input = body.validate(kind)?;
    let items = state
        .full_db()
        .user_store
        .create_codes(kind, &admin.id, input)
        .await
        .map_err(|err| code_error(kind, err))?;
    Ok((
        StatusCode::CREATED,
        [(header::CACHE_CONTROL, "no-store")],
        Json(items),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateRequest {
    note: Option<String>,
    enabled: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_nullable_override")]
    expires_at: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_nullable_override")]
    max_uses: Option<Option<i64>>,
    #[serde(default, deserialize_with = "deserialize_nullable_override")]
    max_users: Option<Option<i64>>,
}

async fn update(
    State(state): State<AppState>,
    headers: HeaderMap,
    Extension(kind): Extension<CodeKind>,
    Path(id): Path<String>,
    Json(body): Json<UpdateRequest>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    let patch = CodePatch {
        enabled: body.enabled,
        note: checked_note(body.note)?,
        expires_at: body
            .expires_at
            .map(|v| v.map(expiry).transpose())
            .transpose()?,
        limit: checked_limit(kind, body.max_uses, body.max_users)?,
    };
    let item = state
        .full_db()
        .user_store
        .update_code(kind, &id, patch)
        .await
        .map_err(|err| code_error(kind, err))?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(item)))
}

async fn delete(
    State(state): State<AppState>,
    headers: HeaderMap,
    Extension(kind): Extension<CodeKind>,
    Path(id): Path<String>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    let deleted = state
        .full_db()
        .user_store
        .delete_codes(kind, vec![id])
        .await
        .map_err(|err| code_error(kind, err))?;
    if deleted == 0 {
        return Err(code_error(kind, CodeError::NotFound));
    }
    Ok(Json(json!({ "success": true })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BatchDeleteRequest {
    ids: Vec<String>,
}

async fn batch_delete(
    State(state): State<AppState>,
    headers: HeaderMap,
    Extension(kind): Extension<CodeKind>,
    Json(body): Json<BatchDeleteRequest>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    if !(1..=1000).contains(&body.ids.len()) || body.ids.iter().any(|id| id.trim().is_empty()) {
        return Err(invalid("ids", "Specify 1 to 1000 code IDs."));
    }
    let deleted = state
        .full_db()
        .user_store
        .delete_codes(kind, body.ids)
        .await
        .map_err(|err| code_error(kind, err))?;
    Ok(Json(json!({ "success": true, "deleted_count": deleted })))
}

async fn uses(
    State(state): State<AppState>,
    headers: HeaderMap,
    Extension(kind): Extension<CodeKind>,
    Path(id): Path<String>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    let uses = state
        .full_db()
        .user_store
        .code_uses(kind, &id)
        .await
        .map_err(|err| code_error(kind, err))?;
    Ok(Json(uses))
}
