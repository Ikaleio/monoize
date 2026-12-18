use super::*;

impl UserStore {
    pub async fn charge_sub_account_balance_nano(
        &self,
        api_key_id: &str,
        user_id: &str,
        amount_nano_usd: i128,
        meta: &Value,
    ) -> Result<PlanChargeAllocation, BillingError> {
        self.charge_balance(user_id, Some(api_key_id), amount_nano_usd, meta.clone())
            .await
    }
    pub async fn transfer_to_sub_account(
        &self,
        api_key_id: &str,
        user_id: &str,
        amount_nano_usd: i128,
    ) -> Result<(i128, i128), BillingError> {
        if amount_nano_usd <= 0 {
            return Err(BillingError::new(
                BillingErrorKind::Internal,
                "transfer amount must be positive",
            ));
        }

        self.wait_for_balance_writes(user_id).await?;
        let _write_guard = self.db.write().await;
        let tx = _write_guard
            .begin()
            .await
            .map_err(|e| BillingError::new(BillingErrorKind::Internal, e.to_string()))?;

        let user = self.lock_user_balance_tx(&tx, user_id).await?;
        let key = self
            .lock_api_key_balance_tx(&tx, api_key_id, user_id)
            .await?;
        if !key.sub_account_enabled {
            return Err(BillingError::new(
                BillingErrorKind::Internal,
                "sub-account not enabled on this key",
            ));
        }

        let new_user_balance = if user.unlimited {
            user.balance
        } else {
            let next = user.balance.checked_sub(amount_nano_usd).ok_or_else(|| {
                BillingError::new(BillingErrorKind::Overflow, "user balance overflow")
            })?;
            if next < 0 {
                return Err(BillingError::new(
                    BillingErrorKind::InsufficientBalance,
                    "insufficient balance for transfer",
                ));
            }
            tx.execute_raw(self.db.stmt(
                "UPDATE users SET balance_nano_usd = $1 WHERE id = $2",
                vec![next.to_string().into(), user_id.into()],
            ))
            .await
            .map_err(|e| BillingError::new(BillingErrorKind::Internal, e.to_string()))?;
            next
        };

        let new_key_balance = key.balance.checked_add(amount_nano_usd).ok_or_else(|| {
            BillingError::new(BillingErrorKind::Overflow, "sub-account balance overflow")
        })?;

        tx.execute_raw(self.db.stmt(
            "UPDATE api_keys SET sub_account_balance_nano = $1 WHERE id = $2",
            vec![new_key_balance.to_string().into(), api_key_id.into()],
        ))
        .await
        .map_err(|e| BillingError::new(BillingErrorKind::Internal, e.to_string()))?;

        let now = crate::timestamps::rfc3339(Timestamp::now());
        if !user.unlimited {
            self.insert_billing_ledger_tx(
                &tx,
                BillingLedgerEntry {
                    user_id,
                    kind: "sub_account_transfer_out",
                    delta_nano_usd: -amount_nano_usd,
                    balance_after_nano_usd: Some(new_user_balance),
                    meta: &serde_json::json!({ "api_key_id": api_key_id }),
                    created_at_rfc3339: &now,
                },
            )
            .await?;
        }
        self.insert_billing_ledger_tx(
            &tx,
            BillingLedgerEntry {
                user_id,
                kind: "sub_account_transfer_in",
                delta_nano_usd: amount_nano_usd,
                balance_after_nano_usd: Some(new_key_balance),
                meta: &serde_json::json!({ "api_key_id": api_key_id }),
                created_at_rfc3339: &now,
            },
        )
        .await?;

        tx.commit()
            .await
            .map_err(|e| BillingError::new(BillingErrorKind::Internal, e.to_string()))?;
        self.balance_cache.invalidate(user_id);
        self.sub_account_balance_cache.invalidate(api_key_id);
        Ok((new_key_balance, new_user_balance))
    }

    pub(super) async fn load_sub_account_balance(
        &self,
        api_key_id: &str,
    ) -> Result<Option<UserBalance>, String> {
        let row = self
            .db
            .read()
            .query_one_raw(self.db.stmt(
                "SELECT user_id, sub_account_balance_nano FROM api_keys WHERE id = $1 AND sub_account_enabled = 1",
                vec![api_key_id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;
        row.map(|row| {
            let raw: String = row
                .try_get("", "sub_account_balance_nano")
                .map_err(|e| e.to_string())?;
            Ok(UserBalance {
                user_id: row.try_get("", "user_id").map_err(|e| e.to_string())?,
                balance_nano_usd: parse_nano_usd(&raw)?,
                balance_unlimited: false,
            })
        })
        .transpose()
    }

    /// DPT-BP2: sub-account balance through `sub_account_balance_cache`.
    pub async fn ensure_sub_account_can_spend(&self, api_key_id: &str) -> Result<(), BillingError> {
        let load = || {
            self.sub_account_balance_cache.get_or_load(
                api_key_id,
                |_| true,
                || self.load_sub_account_balance(api_key_id),
            )
        };
        let missing = || BillingError::new(BillingErrorKind::NotFound, "api key not found");
        let internal = |e: String| BillingError::new(BillingErrorKind::Internal, e);
        let balance = load().await.map_err(internal)?.ok_or_else(missing)?;
        self.wait_for_prior_charges(&balance.user_id).await?;
        let balance = self
            .effective_balance(&balance.user_id, Some(api_key_id))
            .await
            .map_err(internal)?
            .ok_or_else(missing)?;
        if balance.balance_nano_usd <= 0 {
            return Err(BillingError::new(
                BillingErrorKind::InsufficientBalance,
                "insufficient balance",
            ));
        }
        Ok(())
    }
}
