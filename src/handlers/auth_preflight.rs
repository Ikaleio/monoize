use super::*;

pub(super) async fn auth_tenant(
    headers: &HeaderMap,
    state: &AppState,
) -> AppResult<crate::auth::AuthResult> {
    auth_tenant_with_gemini_key(headers, state, None).await
}

/// AK1: `gemini_key` is the Gemini-endpoint credential, from `x-goog-api-key` or the `key`
/// query pair, tried after `Authorization` and `x-api-key`.
pub(super) async fn auth_tenant_with_gemini_key(
    headers: &HeaderMap,
    state: &AppState,
    gemini_key: Option<&str>,
) -> AppResult<crate::auth::AuthResult> {
    if let Some(lite) = state.lite.as_ref() {
        let auth_result = lite.authenticate(headers, gemini_key)?;
        check_ip_whitelist(&auth_result, headers)?;
        return Ok(auth_result);
    }
    let Some(db) = state.db.as_ref() else {
        return Err(AppError::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "missing auth",
        ));
    };
    let token = if let Some(auth_header) = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
    {
        auth_header.strip_prefix("Bearer ").ok_or_else(|| {
            AppError::new(StatusCode::UNAUTHORIZED, "unauthorized", "invalid auth")
        })?
    } else if let Some(api_key) = headers
        .get("x-api-key")
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
        .or(gemini_key)
    {
        api_key
    } else if headers
        .get("x-monoize-internal-source")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value == "playground")
    {
        return authenticate_playground_session(headers, state).await;
    } else {
        return Err(AppError::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "missing auth",
        ));
    };

    let auth_result = state
        .auth
        .authenticate_token(token, Some(&db.user_store))
        .await
        .ok_or_else(|| AppError::new(StatusCode::UNAUTHORIZED, "unauthorized", "invalid token"))?;
    check_ip_whitelist(&auth_result, headers)?;
    Ok(auth_result)
}

const PLAYGROUND_GROUP_LOWEST_PRICE: &str = "__lowest_price__";

fn playground_group_forbidden(message: &'static str) -> AppError {
    AppError::new(StatusCode::FORBIDDEN, "playground_group_forbidden", message)
}

async fn authenticate_playground_session(
    headers: &HeaderMap,
    state: &AppState,
) -> AppResult<crate::auth::AuthResult> {
    let Some(db) = state.db.as_ref() else {
        return Err(AppError::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "missing auth",
        ));
    };
    let user = crate::dashboard_handlers::session_helpers::get_current_user(headers, state).await?;
    let selected_group = headers
        .get("x-monoize-playground-group")
        .map(|value| value.to_str())
        .transpose()
        .map_err(|_| {
            AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_playground_group",
                "playground group header is not valid text",
            )
        })?
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);

    let groups = db.user_store.routing_groups().await.map_err(|error| {
        AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", error)
    })?;
    let plan_access = db
        .user_store
        .get_active_billing_plan_access(&user.id)
        .await
        .map_err(|error| {
            AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", error)
        })?;
    let (plan_group_ids, plan_model_limits) = match plan_access {
        Some((g, m)) => (Some(g), m),
        None => (None, Vec::new()),
    };
    let permitted =
        crate::users::resolve_user_permitted_groups(&user, &groups, plan_group_ids.as_deref());

    let effective_groups = match selected_group.as_deref() {
        None => {
            let ids: Vec<String> = permitted.into_iter().map(|g| g.id).collect();
            if ids.is_empty() {
                return Err(playground_group_forbidden(
                    "playground routing group is unavailable",
                ));
            }
            ids
        }
        Some(PLAYGROUND_GROUP_LOWEST_PRICE) => {
            let ids: Vec<String> = crate::users::sort_groups_lowest_price(&permitted)
                .into_iter()
                .map(|g| g.id)
                .collect();
            if ids.is_empty() {
                return Err(playground_group_forbidden(
                    "playground routing group is unavailable",
                ));
            }
            ids
        }
        Some(selected) => {
            if !permitted.iter().any(|group| group.id == selected) {
                return Err(playground_group_forbidden(
                    "playground routing group is not selectable",
                ));
            }
            vec![selected.to_string()]
        }
    };

    Ok(crate::auth::AuthResult {
        client_session_ids: Vec::new(),
        tenant_id: user.id.clone(),
        user_id: Some(user.id),
        username: Some(user.username),
        user_role: user.role,
        internal_source: Some(crate::auth::InternalRequestSource::Playground),
        api_key_id: None,
        api_key_name: None,
        max_multiplier: None,
        transforms: Vec::new(),
        media_policy: Default::default(),
        downstream_wire: Default::default(),
        model_redirects: Vec::new(),
        effective_groups: Some(effective_groups),
        model_limits: Vec::new(),
        plan_model_limits,
        ip_whitelist: Vec::new(),
        sub_account_enabled: false,
        sub_account_balance_nano: "0".to_string(),
        reasoning_envelope_enabled: true,
        request_capture_mode: crate::users::RequestCaptureMode::Off,
        request_capture_retention: crate::users::RequestCaptureRetention::default(),
        responses_ws_mode: crate::users::ResponsesWsMode::Auto,
        passthrough_api_key: None,
    })
}

async fn ensure_balance_before_forward(
    state: &AppState,
    auth: &crate::auth::AuthResult,
) -> AppResult<()> {
    let Some(db) = state.db.as_ref() else {
        return Ok(());
    };
    if state.node.is_replica() {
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

/// Whether an attempt can settle a positive charge: a priced model row, or
/// requested server tools that carry tool charges even in a free settlement
/// (MP-F2, MP-T9).
fn can_charge(attempt: &MonoizeAttempt) -> bool {
    attempt.model_price.is_some() || !attempt.requested_tools.is_empty()
}

/// The billing groups of `attempts` that the plan of the tenant pays for now.
async fn plan_covered_groups(
    state: &AppState,
    auth: &crate::auth::AuthResult,
    attempts: &[MonoizeAttempt],
) -> AppResult<Vec<String>> {
    let (Some(db), Some(user_id), Some(api_key_id)) = (
        state.db.as_ref(),
        auth.user_id.as_deref(),
        auth.api_key_id.as_deref(),
    ) else {
        return Ok(Vec::new());
    };
    let mut groups: Vec<_> = attempts
        .iter()
        .filter_map(|attempt| attempt.billing_group_id.clone())
        .collect();
    groups.sort();
    groups.dedup();
    let subject = if auth.sub_account_enabled {
        api_key_id
    } else {
        user_id
    };
    let metering = state.metering.as_ref().filter(|_| state.node.is_replica());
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
    state: &AppState,
    auth: &crate::auth::AuthResult,
    attempts: &mut Vec<MonoizeAttempt>,
) -> AppResult<()> {
    if state.db.is_none() || !attempts.iter().any(can_charge) {
        return Ok(());
    }
    let covered = plan_covered_groups(state, auth, attempts).await?;
    let needs_balance = |attempt: &MonoizeAttempt| {
        let group = attempt.billing_group_id.as_ref();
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
    state: &AppState,
    auth: &crate::auth::AuthResult,
) -> AppResult<()> {
    let Some(db) = state.db.as_ref() else {
        return Ok(());
    };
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
