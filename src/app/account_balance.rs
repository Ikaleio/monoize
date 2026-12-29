use crate::app::AppState;
use crate::users::currency::{format_nano_to_usd, parse_nano_usd};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use monoize_core::error::{AppError, AppResult};
use monoize_core::handlers::auth_tenant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct EffectiveBalance {
    nano_usd: i128,
    unlimited: bool,
}

fn unauthorized(message: &'static str) -> AppError {
    AppError::new(StatusCode::UNAUTHORIZED, "unauthorized", message)
}

fn internal_error(message: impl Into<String>) -> AppError {
    AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", message)
}

async fn effective_balance(
    state: &AppState,
    auth: &monoize_core::auth::AuthResult,
) -> AppResult<EffectiveBalance> {
    let db = &state.db;
    let api_key_id = auth
        .api_key_id
        .as_deref()
        .ok_or_else(|| unauthorized("api key not found"))?;
    let authenticated_user_id = auth
        .user_id
        .as_deref()
        .ok_or_else(|| unauthorized("user not found"))?;
    let api_key = db
        .user_store
        .get_api_key_by_id(api_key_id)
        .await
        .map_err(internal_error)?
        .ok_or_else(|| unauthorized("api key not found"))?;
    if api_key.user_id != authenticated_user_id {
        return Err(unauthorized("api key owner mismatch"));
    }

    if state.metering.is_none() {
        db.user_store
            .wait_for_prior_charges(authenticated_user_id)
            .await;
        let balance = db
            .user_store
            .effective_balance(
                authenticated_user_id,
                api_key.sub_account_enabled.then_some(api_key_id),
            )
            .await
            .map_err(internal_error)?
            .ok_or_else(|| unauthorized("user not found"))?;
        if balance.user_id != authenticated_user_id {
            return Err(unauthorized("user mismatch"));
        }
        return Ok(EffectiveBalance {
            nano_usd: balance.balance_nano_usd,
            unlimited: !api_key.sub_account_enabled && balance.balance_unlimited,
        });
    }

    let (stored_balance, unlimited, subject_id) = if api_key.sub_account_enabled {
        let balance = parse_nano_usd(&api_key.sub_account_balance_nano).map_err(|error| {
            internal_error(format!("invalid stored sub-account balance: {error}"))
        })?;
        (balance, false, api_key_id)
    } else {
        let balance = db
            .user_store
            .get_user_balance_uncached(authenticated_user_id)
            .await
            .map_err(internal_error)?
            .ok_or_else(|| unauthorized("user not found"))?;
        if balance.user_id != authenticated_user_id {
            return Err(unauthorized("user mismatch"));
        }
        (
            balance.balance_nano_usd,
            balance.balance_unlimited,
            authenticated_user_id,
        )
    };

    if unlimited {
        return Ok(EffectiveBalance {
            nano_usd: stored_balance,
            unlimited: true,
        });
    }

    let pending_deductions = state
        .metering
        .as_ref()
        .map(|metering| metering.pending().outstanding(subject_id))
        .unwrap_or(0);
    let nano_usd = stored_balance
        .checked_sub(pending_deductions)
        .ok_or_else(|| internal_error("effective balance overflow"))?;
    Ok(EffectiveBalance {
        nano_usd,
        unlimited: false,
    })
}

pub async fn codex_usage(State(state): State<AppState>, headers: HeaderMap) -> AppResult<Response> {
    let auth = auth_tenant(&headers, &state.gateway).await?;
    let balance = effective_balance(&state, &auth).await?;
    let available = balance.unlimited || balance.nano_usd > 0;
    let balance_usd = (!balance.unlimited).then(|| format_nano_to_usd(balance.nano_usd));
    Ok(monoize_core::balance_compat::codex(available, balance_usd))
}

pub async fn deepseek_user_balance(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let auth = auth_tenant(&headers, &state.gateway).await?;
    let balance = effective_balance(&state, &auth).await?;
    let balance_usd = format_nano_to_usd(balance.nano_usd);

    Ok(monoize_core::balance_compat::deepseek(
        balance.unlimited || balance.nano_usd > 0,
        &balance_usd,
    ))
}
