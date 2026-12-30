use super::*;
use crate::users::ApiKeyGroupRoutingMode;

struct PreValidatedApiKeyInput {
    canonical_ip_whitelist: Option<Vec<String>>,
    requested_sub_account_balance: Option<i128>,
    expected_sub_account_balance: Option<i128>,
}

struct ResolvedApiKeyUpdate {
    canonical_ip_whitelist: Option<Vec<String>>,
    requested_sub_account_balance: Option<i128>,
    expected_sub_account_balance: Option<i128>,
    disabling_sub_account: bool,
    group_fields_changed: bool,
    effective_group_routing_mode: ApiKeyGroupRoutingMode,
    effective_group_ids: Vec<String>,
}

impl UserStore {
    fn pre_validate_api_key_input(
        &self,
        input: &UpdateApiKeyInput,
        caller_is_admin: bool,
        owner_is_admin: bool,
    ) -> Result<PreValidatedApiKeyInput, BalanceMutationError> {
        validate_positive_max_multiplier(input.max_multiplier.flatten())?;
        if let Some(Some(expires_at)) = input.expires_at.as_ref() {
            crate::timestamps::parse(expires_at)
                .map_err(|_| "expires_at must be a valid RFC3339 timestamp".to_string())?;
        }
        if let Some(transforms) = &input.transforms {
            validate_api_key_transforms(transforms, owner_is_admin, &self.custom_transforms.get())?;
        }
        if let Some(model_redirects) = &input.model_redirects {
            validate_model_redirects(model_redirects)?;
        }
        let canonical_ip_whitelist = input
            .ip_whitelist
            .as_ref()
            .map(|entries| canonicalize_ip_whitelist(entries))
            .transpose()?;
        if input.sub_account_balance_nano_usd.is_some() && !caller_is_admin {
            return Err("only admins may set a sub-account balance"
                .to_string()
                .into());
        }
        if input.sub_account_enabled == Some(false) && input.sub_account_balance_nano_usd.is_some()
        {
            return Err(
                "sub-account balance cannot be supplied while disabling sub-account billing"
                    .to_string()
                    .into(),
            );
        }
        if input.expected_sub_account_balance_nano_usd.is_some()
            && input.sub_account_balance_nano_usd.is_none()
        {
            return Err(
                "expected sub-account balance requires sub_account_balance_nano_usd"
                    .to_string()
                    .into(),
            );
        }
        let requested_sub_account_balance = input
            .sub_account_balance_nano_usd
            .as_deref()
            .map(parse_nano_usd)
            .transpose()?;
        let expected_sub_account_balance = input
            .expected_sub_account_balance_nano_usd
            .as_deref()
            .map(parse_nano_usd)
            .transpose()?;
        Ok(PreValidatedApiKeyInput {
            canonical_ip_whitelist,
            requested_sub_account_balance,
            expected_sub_account_balance,
        })
    }

    fn resolve_api_key_update(
        input: &UpdateApiKeyInput,
        pre: PreValidatedApiKeyInput,
        existing_key: &ApiKey,
    ) -> Result<ResolvedApiKeyUpdate, BalanceMutationError> {
        let resulting_sub_account_enabled = input
            .sub_account_enabled
            .unwrap_or(existing_key.sub_account_enabled);
        if pre
            .requested_sub_account_balance
            .is_some_and(|balance| balance != 0)
            && !resulting_sub_account_enabled
        {
            return Err(
                "a non-zero sub-account balance requires sub-account billing to be enabled"
                    .to_string()
                    .into(),
            );
        }
        let group_fields_changed = input.group_routing_mode.is_some() || input.group_ids.is_some();
        let effective_group_routing_mode = input
            .group_routing_mode
            .unwrap_or(existing_key.group_routing_mode);
        let effective_group_ids = if effective_group_routing_mode != ApiKeyGroupRoutingMode::Custom
        {
            if input.group_ids.as_ref().is_some_and(|ids| !ids.is_empty()) {
                return Err("group_ids requires group_routing_mode custom"
                    .to_string()
                    .into());
            }
            Vec::new()
        } else {
            let group_ids = input
                .group_ids
                .as_deref()
                .map(canonicalize_group_ids)
                .unwrap_or_else(|| existing_key.group_ids.clone());
            if group_fields_changed && group_ids.is_empty() {
                return Err(
                    "group_ids must be non-empty when group_routing_mode is custom"
                        .to_string()
                        .into(),
                );
            }
            group_ids
        };
        Ok(ResolvedApiKeyUpdate {
            canonical_ip_whitelist: pre.canonical_ip_whitelist,
            requested_sub_account_balance: pre.requested_sub_account_balance,
            expected_sub_account_balance: pre.expected_sub_account_balance,
            disabling_sub_account: input.sub_account_enabled == Some(false),
            group_fields_changed,
            effective_group_routing_mode,
            effective_group_ids,
        })
    }

    async fn execute_sub_account_key_update(
        &self,
        key_id: &str,
        owner_user_id: &str,
        input: &UpdateApiKeyInput,
        validated: &ResolvedApiKeyUpdate,
        query: &str,
        values: Vec<SeaValue>,
    ) -> Result<(), BalanceMutationError> {
        self.wait_for_balance_writes(owner_user_id)
            .await
            .map_err(|error| error.message)?;
        let write = self.db.write().await;
        let tx = write.begin().await.map_err(|e| e.to_string())?;
        let user = self
            .lock_user_balance_tx(&tx, owner_user_id)
            .await
            .map_err(|e| e.message)?;
        let key = self
            .lock_api_key_balance_tx(&tx, key_id, owner_user_id)
            .await
            .map_err(|e| e.message)?;

        if validated.disabling_sub_account && (key.sub_account_enabled || key.balance != 0) {
            self.settle_disabled_sub_account_tx(&tx, key_id, owner_user_id, user, key.balance)
                .await?;
        } else if let Some(new_balance) = validated.requested_sub_account_balance {
            if new_balance != 0 && !input.sub_account_enabled.unwrap_or(key.sub_account_enabled) {
                return Err(BalanceMutationError::BalanceChanged);
            }
            if validated
                .expected_sub_account_balance
                .is_some_and(|expected| expected != key.balance)
            {
                return Err(BalanceMutationError::BalanceChanged);
            }
            self.set_sub_account_balance_tx(
                &tx,
                key_id,
                owner_user_id,
                user,
                key.balance,
                new_balance,
            )
            .await?;
        }

        tx.execute_raw(self.db.stmt(query, values))
            .await
            .map_err(|e| e.to_string())?;
        tx.commit().await.map_err(|e| e.to_string())?;
        if validated.disabling_sub_account
            || validated
                .requested_sub_account_balance
                .is_some_and(|balance| balance < key.balance)
        {
            self.balance_cache.invalidate(owner_user_id);
        }
        Ok(())
    }

    /// Update an existing API key with new fields
    pub async fn update_api_key(
        &self,
        key_id: &str,
        mut input: UpdateApiKeyInput,
        caller_is_admin: bool,
        owner_is_admin: bool,
    ) -> Result<ApiKey, BalanceMutationError> {
        lower_legacy_update(
            &mut input.transforms,
            &mut input.media_policy,
            &mut input.downstream_wire,
            &mut input.capability_overrides,
        )?;
        validate_api_key_policies(
            input.media_policy.as_ref(),
            input.capability_overrides.as_deref().unwrap_or_default(),
        )?;
        if let Some(wire) = &input.downstream_wire {
            monoize_core::transforms::legacy::validate_downstream_wire(wire)?;
        }
        let pre = self.pre_validate_api_key_input(&input, caller_is_admin, owner_is_admin)?;
        let existing_key = self
            .get_api_key_by_id(key_id)
            .await?
            .ok_or_else(|| "API key not found".to_string())?;
        let validated = Self::resolve_api_key_update(&input, pre, &existing_key)?;
        let (set_clauses, mut values, idx) = api_key_update_assignments(&input, &validated)?;
        if set_clauses.is_empty() {
            return Ok(existing_key);
        }

        if validated.group_fields_changed
            && validated.effective_group_routing_mode == ApiKeyGroupRoutingMode::Custom
        {
            let owner = self
                .get_user_by_id(&existing_key.user_id)
                .await?
                .ok_or_else(|| "user not found".to_string())?;
            self.validate_api_key_group_selection(&owner, &validated.effective_group_ids)
                .await?;
        }

        values.push(key_id.into());
        let query = format!(
            "UPDATE api_keys SET {} WHERE id = ${idx}",
            set_clauses.join(", ")
        );

        if validated.disabling_sub_account || validated.requested_sub_account_balance.is_some() {
            self.execute_sub_account_key_update(
                key_id,
                &existing_key.user_id,
                &input,
                &validated,
                &query,
                values,
            )
            .await?;
        } else {
            self.db
                .write()
                .await
                .execute_raw(self.db.stmt(&query, values))
                .await
                .map_err(|e| e.to_string())?;
        }

        self.sub_account_balance_cache.invalidate(key_id);
        if validated.requested_sub_account_balance.is_none() || set_clauses.len() != 1 {
            self.api_key_cache.invalidate_by_key_id(key_id);
        }

        self.get_api_key_by_id(key_id)
            .await?
            .ok_or_else(|| "API key not found after update".to_string().into())
    }

    /// Returns the disabled sub-account's balance to its owner and zeroes it.
    async fn settle_disabled_sub_account_tx(
        &self,
        tx: &DatabaseTransaction,
        key_id: &str,
        user_id: &str,
        user: LockedUserBalance,
        key_balance: i128,
    ) -> Result<(), BalanceMutationError> {
        let balance_after = if user.unlimited {
            None
        } else {
            let next = user
                .balance
                .checked_add(key_balance)
                .ok_or_else(|| "sub-account disable settlement overflow".to_string())?;
            tx.execute_raw(self.db.stmt(
                "UPDATE users SET balance_nano_usd = $1, updated_at = $2 WHERE id = $3",
                vec![
                    next.to_string().into(),
                    crate::timestamps::rfc3339(Timestamp::now()).into(),
                    user_id.into(),
                ],
            ))
            .await
            .map_err(|e| e.to_string())?;
            Some(next)
        };

        tx.execute_raw(self.db.stmt(
            "UPDATE api_keys SET sub_account_balance_nano = '0' WHERE id = $1",
            vec![key_id.into()],
        ))
        .await
        .map_err(|e| e.to_string())?;

        if key_balance != 0 {
            let now = crate::timestamps::rfc3339(Timestamp::now());
            let kind = if key_balance > 0 {
                "sub_account_refund"
            } else {
                "sub_account_debt_transfer"
            };
            self.insert_billing_ledger_tx(
                tx,
                BillingLedgerEntry {
                    user_id,
                    kind,
                    delta_nano_usd: key_balance,
                    balance_after_nano_usd: balance_after,
                    meta: &serde_json::json!({ "api_key_id": key_id }),
                    created_at_rfc3339: &now,
                },
            )
            .await
            .map_err(|e| e.message)?;
        }
        Ok(())
    }

    /// Records an admin-set sub-account balance; a decrease is refunded to the owner.
    async fn set_sub_account_balance_tx(
        &self,
        tx: &DatabaseTransaction,
        key_id: &str,
        user_id: &str,
        user: LockedUserBalance,
        key_balance: i128,
        new_balance: i128,
    ) -> Result<(), BalanceMutationError> {
        let now = crate::timestamps::rfc3339(Timestamp::now());
        if new_balance < key_balance {
            let refund = key_balance
                .checked_sub(new_balance)
                .ok_or_else(|| "sub-account refund overflow".to_string())?;
            let balance_after = if user.unlimited {
                None
            } else {
                let next = user
                    .balance
                    .checked_add(refund)
                    .ok_or_else(|| "sub-account refund overflow".to_string())?;
                tx.execute_raw(self.db.stmt(
                    "UPDATE users SET balance_nano_usd = $1, updated_at = $2 WHERE id = $3",
                    vec![next.to_string().into(), now.clone().into(), user_id.into()],
                ))
                .await
                .map_err(|e| e.to_string())?;
                Some(next)
            };
            self.insert_billing_ledger_tx(
                tx,
                BillingLedgerEntry {
                    user_id,
                    kind: "sub_account_refund",
                    delta_nano_usd: refund,
                    balance_after_nano_usd: balance_after,
                    meta: &serde_json::json!({
                        "api_key_id": key_id,
                        "balance_before_nano_usd": key_balance.to_string(),
                        "balance_after_nano_usd": new_balance.to_string(),
                    }),
                    created_at_rfc3339: &now,
                },
            )
            .await
            .map_err(|e| e.message)?;
        } else if new_balance > key_balance {
            let increase = new_balance
                .checked_sub(key_balance)
                .ok_or_else(|| "sub-account adjustment overflow".to_string())?;
            self.insert_billing_ledger_tx(
                tx,
                BillingLedgerEntry {
                    user_id,
                    kind: "admin_sub_account_adjustment",
                    delta_nano_usd: increase,
                    balance_after_nano_usd: Some(new_balance),
                    meta: &serde_json::json!({
                        "api_key_id": key_id,
                        "balance_before_nano_usd": key_balance.to_string(),
                        "balance_after_nano_usd": new_balance.to_string(),
                    }),
                    created_at_rfc3339: &now,
                },
            )
            .await
            .map_err(|e| e.message)?;
        }
        Ok(())
    }
}

struct SqlSetBuilder {
    set_clauses: Vec<String>,
    values: Vec<SeaValue>,
}

impl SqlSetBuilder {
    fn new() -> Self {
        Self {
            set_clauses: Vec::new(),
            values: Vec::new(),
        }
    }

    fn push(&mut self, col: &str, val: SeaValue) {
        let idx = self.values.len() + 1;
        self.set_clauses.push(format!("{col} = ${idx}"));
        self.values.push(val);
    }

    fn push_bool(&mut self, col: &str, val: Option<bool>) {
        if let Some(v) = val {
            self.push(col, SeaValue::Int(Some(i32::from(v))));
        }
    }

    fn push_json<T: serde::Serialize>(&mut self, col: &str, val: &T) -> Result<(), String> {
        let encoded = serde_json::to_string(val).map_err(|e| e.to_string())?;
        self.push(col, encoded.into());
        Ok(())
    }
}

/// Builds the `SET` assignments for the supplied fields; `idx` is the next bind index.
fn api_key_update_assignments(
    input: &UpdateApiKeyInput,
    validated: &ResolvedApiKeyUpdate,
) -> Result<(Vec<String>, Vec<SeaValue>, usize), String> {
    let mut b = SqlSetBuilder::new();

    if let Some(name) = &input.name {
        b.push("name", name.clone().into());
    }
    b.push_bool("enabled", input.enabled);
    b.push_bool("sub_account_enabled", input.sub_account_enabled);
    if let Some(sub_account_balance) = validated.requested_sub_account_balance {
        b.push(
            "sub_account_balance_nano",
            sub_account_balance.to_string().into(),
        );
    }
    if let Some(model_limits) = &input.model_limits {
        b.push_json("model_limits", &canonicalize_group_ids(model_limits))?;
    }
    if let Some(ip_whitelist) = &validated.canonical_ip_whitelist {
        b.push_json("ip_whitelist", ip_whitelist)?;
    }
    if validated.group_fields_changed {
        b.push(
            "group_routing_mode",
            validated.effective_group_routing_mode.as_str().into(),
        );
        b.push(
            "group_ids",
            serialize_group_ids_json(&validated.effective_group_ids)?.into(),
        );
    }
    if let Some(max_multiplier) = input.max_multiplier {
        match max_multiplier {
            Some(value) => b.push("max_multiplier", value.to_string().into()),
            None => b.set_clauses.push("max_multiplier = NULL".to_string()),
        }
    }
    if let Some(transforms) = &input.transforms {
        b.push_json("transforms", transforms)?;
    }
    if let Some(media) = &input.media_policy {
        b.push_json("media_policy_json", media)?;
    }
    if let Some(wire) = &input.downstream_wire {
        b.push_json("downstream_wire_json", wire)?;
    }
    if let Some(caps) = &input.capability_overrides {
        b.push_json("capability_overrides_json", caps)?;
    }
    if let Some(model_redirects) = &input.model_redirects {
        b.push_json("model_redirects", model_redirects)?;
    }
    b.push_bool(
        "reasoning_envelope_enabled",
        input.reasoning_envelope_enabled,
    );
    if let Some(request_capture_mode) = input.request_capture_mode {
        b.push("request_capture_mode", request_capture_mode.as_str().into());
    }
    if let Some(request_capture_retention) = input.request_capture_retention {
        b.push(
            "request_capture_retention",
            request_capture_retention.as_str().into(),
        );
    }
    if let Some(responses_ws_mode) = input.responses_ws_mode {
        b.push("responses_ws_mode", responses_ws_mode.as_str().into());
    }
    if let Some(expires_at) = &input.expires_at {
        match expires_at {
            Some(expires_at) => b.push("expires_at", expires_at.clone().into()),
            None => b.set_clauses.push("expires_at = NULL".to_string()),
        }
    }

    let idx = b.values.len() + 1;
    Ok((b.set_clauses, b.values, idx))
}
