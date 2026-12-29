use super::{ServerHost, billing::balance_charge_error};
use crate::model_price_store::PriceSnapshot;
use axum::http::StatusCode;
use monoize_core::error::{AppError, AppResult};
use monoize_core::handlers::MonoizeAttempt;

async fn ensure_balance_before_forward(
    state: &ServerHost,
    auth: &monoize_core::auth::AuthResult,
) -> AppResult<()> {
    let db = &state.db;
    if state.replica {
        // M7: replica preflight subtracts locally unshipped charges.
        return ensure_replica_can_spend(state, auth).await;
    }
    let Some(user_id) = auth.user_id.as_deref() else {
        return Ok(());
    };
    if auth.sub_account_enabled {
        let Some(api_key_id) = auth.api_key_id.as_deref() else {
            return Ok(());
        };
        return db
            .user_store
            .ensure_sub_account_can_spend(user_id, api_key_id)
            .await
            .map_err(|err| balance_charge_error(err, "api key not found"));
    }
    db.user_store
        .ensure_user_can_spend(user_id)
        .await
        .map_err(|err| balance_charge_error(err, "user not found"))
}

/// The billing groups of `attempts` that the plan of the tenant pays for now.
async fn plan_covered_groups(
    state: &ServerHost,
    auth: &monoize_core::auth::AuthResult,
    attempts: &[MonoizeAttempt],
) -> AppResult<Vec<String>> {
    let db = &state.db;
    let (Some(user_id), Some(api_key_id)) = (auth.user_id.as_deref(), auth.api_key_id.as_deref())
    else {
        return Ok(Vec::new());
    };
    let mut groups: Vec<_> = attempts
        .iter()
        .filter_map(|attempt| attempt.group_id.clone())
        .collect();
    groups.sort();
    groups.dedup();
    let subject = if auth.sub_account_enabled {
        api_key_id
    } else {
        user_id
    };
    let metering = state.metering.as_ref().filter(|_| state.replica);
    let pending = metering.map_or(0, |metering| metering.pending().outstanding(subject));
    db.user_store
        .plan_covered_groups(user_id, groups, pending)
        .await
        .map_err(|error| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", error))
}

/// Refuses a request that its tenant cannot pay for. Without a balance, only
/// the attempts that the plan covers stay, so no retry can reach a channel
/// that would overdraw it.
pub(super) async fn keep_payable_attempts(
    state: &ServerHost,
    auth: &monoize_core::auth::AuthResult,
    attempts: &mut Vec<MonoizeAttempt>,
    prices: &PriceSnapshot,
    requested_tools: &[&str],
) -> AppResult<()> {
    // A free model can still run a paid tool.
    let can_charge = |attempt: &MonoizeAttempt| {
        !requested_tools.is_empty() || prices.row(&attempt.pricing_model_key).is_some()
    };
    if !attempts.iter().any(can_charge) {
        return Ok(());
    }
    let covered = plan_covered_groups(state, auth, attempts).await?;
    let needs_balance = |attempt: &MonoizeAttempt| {
        let group = attempt.group_id.as_ref();
        can_charge(attempt) && !group.is_some_and(|group| covered.contains(group))
    };
    if !attempts.iter().any(needs_balance) {
        return Ok(());
    }
    match ensure_balance_before_forward(state, auth).await {
        Err(error) if error.code == "insufficient_balance" && !covered.is_empty() => {
            attempts.retain(|attempt| !needs_balance(attempt));
            Ok(())
        }
        result => result,
    }
}

/// M7: effective-balance preflight for replicas. Mirrors the primary's
/// `ensure_user_can_spend` / `ensure_sub_account_can_spend` semantics while
/// subtracting charges that are still queued for shipment to the primary.
async fn ensure_replica_can_spend(
    state: &ServerHost,
    auth: &monoize_core::auth::AuthResult,
) -> AppResult<()> {
    let db = &state.db;
    let Some(metering) = state.metering.as_ref() else {
        return Ok(());
    };
    let outstanding_for = |subject: &str| metering.pending().outstanding(subject);
    if auth.sub_account_enabled {
        if let Some(api_key_id) = auth.api_key_id.as_deref() {
            let key = db
                .user_store
                .get_api_key_by_id(api_key_id)
                .await
                .map_err(|err| {
                    AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", err)
                })?
                .ok_or_else(|| {
                    AppError::new(
                        StatusCode::UNAUTHORIZED,
                        "unauthorized",
                        "api key not found",
                    )
                })?;
            if key.sub_account_enabled {
                let stored: i128 = key.sub_account_balance_nano.trim().parse().map_err(|err| {
                    AppError::new(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "internal_error",
                        format!("invalid stored sub-account balance: {err}"),
                    )
                })?;
                let effective = stored - outstanding_for(api_key_id);
                if effective <= 0 {
                    return Err(AppError::new(
                        StatusCode::PAYMENT_REQUIRED,
                        "insufficient_balance",
                        "insufficient balance",
                    ));
                }
                return Ok(());
            }
            // Not sub-account-enabled: charges fall back to the owning user row.
            return ensure_replica_user_can_spend(&db.user_store, &key.user_id, outstanding_for)
                .await;
        }
        return Ok(());
    }
    let Some(user_id) = auth.user_id.as_deref() else {
        return Ok(());
    };
    ensure_replica_user_can_spend(&db.user_store, user_id, outstanding_for).await
}

async fn ensure_replica_user_can_spend(
    user_store: &crate::users::UserStore,
    user_id: &str,
    outstanding_for: impl Fn(&str) -> i128,
) -> AppResult<()> {
    let balance = user_store
        .get_user_balance_uncached(user_id)
        .await
        .map_err(|err| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", err))?
        .ok_or_else(|| AppError::new(StatusCode::UNAUTHORIZED, "unauthorized", "user not found"))?;
    if balance.balance_unlimited {
        return Ok(());
    }
    let effective = balance.balance_nano_usd - outstanding_for(user_id);
    if effective <= 0 {
        return Err(AppError::new(
            StatusCode::PAYMENT_REQUIRED,
            "insufficient_balance",
            "insufficient balance",
        ));
    }
    Ok(())
}
