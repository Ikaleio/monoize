use super::*;

pub(crate) struct BillingLedgerEntry<'a> {
    pub(crate) user_id: &'a str,
    pub(crate) kind: &'a str,
    pub(crate) delta_nano_usd: i128,
    pub(crate) balance_after_nano_usd: Option<i128>,
    pub(crate) meta: &'a Value,
    pub(crate) created_at_rfc3339: &'a str,
}

pub(super) fn adjustment_meta(
    actor: &str,
    current: &LockedUserBalance,
    balance: i128,
    unlimited: bool,
    note: Option<String>,
) -> Value {
    let mut meta = serde_json::json!({
        "actor_user_id": actor,
        "before_balance_nano_usd": current.balance.to_string(),
        "after_balance_nano_usd": balance.to_string(),
        "before_balance_unlimited": current.unlimited,
        "after_balance_unlimited": unlimited,
    });
    if let Some(note) = note {
        meta["note"] = Value::String(note);
    }
    meta
}

impl UserStore {
    pub(crate) async fn lock_user_balance_tx(
        &self,
        tx: &DatabaseTransaction,
        user_id: &str,
    ) -> Result<LockedUserBalance, BillingError> {
        let sql = if self.db.is_postgres() {
            "SELECT balance_nano_usd, balance_unlimited FROM users WHERE id = $1 FOR UPDATE"
        } else {
            "SELECT balance_nano_usd, balance_unlimited FROM users WHERE id = $1"
        };
        let row = tx
            .query_one_raw(self.db.stmt(sql, vec![user_id.into()]))
            .await
            .map_err(|e| BillingError::new(BillingErrorKind::Internal, e.to_string()))?
            .ok_or_else(|| BillingError::new(BillingErrorKind::NotFound, "user not found"))?;
        let raw: String = row
            .try_get("", "balance_nano_usd")
            .map_err(|e| BillingError::new(BillingErrorKind::Internal, e.to_string()))?;
        let balance = parse_nano_usd(&raw)
            .map_err(|e| BillingError::new(BillingErrorKind::InvalidStoredBalance, e))?;
        let unlimited = row
            .try_get::<i32>("", "balance_unlimited")
            .map_err(|e| BillingError::new(BillingErrorKind::Internal, e.to_string()))?
            == 1;
        Ok(LockedUserBalance { balance, unlimited })
    }

    pub(super) async fn lock_api_key_balance_tx(
        &self,
        tx: &DatabaseTransaction,
        api_key_id: &str,
        expected_user_id: &str,
    ) -> Result<LockedApiKeyBalance, BillingError> {
        let sql = if self.db.is_postgres() {
            "SELECT user_id, sub_account_enabled, sub_account_balance_nano FROM api_keys WHERE id = $1 FOR UPDATE"
        } else {
            "SELECT user_id, sub_account_enabled, sub_account_balance_nano FROM api_keys WHERE id = $1"
        };
        let row = tx
            .query_one_raw(self.db.stmt(sql, vec![api_key_id.into()]))
            .await
            .map_err(|e| BillingError::new(BillingErrorKind::Internal, e.to_string()))?
            .ok_or_else(|| BillingError::new(BillingErrorKind::NotFound, "api key not found"))?;
        let user_id: String = row
            .try_get("", "user_id")
            .map_err(|e| BillingError::new(BillingErrorKind::Internal, e.to_string()))?;
        if user_id != expected_user_id {
            return Err(BillingError::new(
                BillingErrorKind::NotFound,
                "api key owner does not match user",
            ));
        }
        let raw: String = row
            .try_get("", "sub_account_balance_nano")
            .map_err(|e| BillingError::new(BillingErrorKind::Internal, e.to_string()))?;
        let balance = parse_nano_usd(&raw)
            .map_err(|e| BillingError::new(BillingErrorKind::InvalidStoredBalance, e))?;
        let sub_account_enabled = row
            .try_get::<i32>("", "sub_account_enabled")
            .map_err(|e| BillingError::new(BillingErrorKind::Internal, e.to_string()))?
            == 1;
        Ok(LockedApiKeyBalance {
            user_id,
            balance,
            sub_account_enabled,
        })
    }

    pub(super) fn user_balance_from_row(row: &QueryResult) -> Result<UserBalance, String> {
        let balance_raw: String = row
            .try_get("", "balance_nano_usd")
            .map_err(|e| e.to_string())?;
        Ok(UserBalance {
            user_id: row.try_get("", "id").map_err(|e| e.to_string())?,
            balance_nano_usd: parse_nano_usd(&balance_raw)?,
            balance_unlimited: row
                .try_get::<i32>("", "balance_unlimited")
                .map_err(|e| e.to_string())?
                == 1,
        })
    }

    pub(super) async fn load_user_balance(
        &self,
        user_id: &str,
    ) -> Result<Option<UserBalance>, String> {
        let row = self
            .db
            .read()
            .query_one_raw(self.db.stmt(
                "SELECT id, balance_nano_usd, balance_unlimited FROM users WHERE id = $1",
                vec![user_id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;
        row.map(|row| Self::user_balance_from_row(&row)).transpose()
    }

    pub async fn get_user_balance(&self, user_id: &str) -> Result<Option<UserBalance>, String> {
        self.effective_balance(user_id, None).await
    }
    /// Replica preflight (M7): persisted balance without the 30s dashboard cache.
    pub async fn get_user_balance_uncached(
        &self,
        user_id: &str,
    ) -> Result<Option<UserBalance>, String> {
        self.load_user_balance(user_id).await
    }

    pub async fn ensure_user_can_spend(&self, user_id: &str) -> Result<(), BillingError> {
        self.wait_for_prior_charges(user_id).await;
        let balance = self
            .get_user_balance(user_id)
            .await
            .map_err(|e| BillingError::new(BillingErrorKind::Internal, e))?
            .ok_or_else(|| BillingError::new(BillingErrorKind::NotFound, "user not found"))?;
        if balance.balance_unlimited || balance.balance_nano_usd > 0 {
            return Ok(());
        }
        Err(BillingError::new(
            BillingErrorKind::InsufficientBalance,
            "insufficient balance",
        ))
    }
    pub async fn charge_user_balance_nano(
        &self,
        user_id: &str,
        amount_nano_usd: i128,
        meta: &Value,
    ) -> Result<PlanChargeAllocation, BillingError> {
        self.charge_balance(user_id, None, amount_nano_usd, meta.clone())
            .await
    }

    pub async fn admin_adjust_user_balance(
        &self,
        user_id: &str,
        balance_nano_usd: Option<String>,
        balance_unlimited: Option<bool>,
        actor_user_id: &str,
    ) -> Result<(), String> {
        if balance_nano_usd.is_none() && balance_unlimited.is_none() {
            return Ok(());
        }
        self.wait_for_balance_writes(user_id)
            .await
            .map_err(|e| e.message)?;
        let _write_guard = self.db.write().await;
        let tx = _write_guard.begin().await.map_err(|e| e.to_string())?;
        let current = self
            .lock_user_balance_tx(&tx, user_id)
            .await
            .map_err(|e| e.message)?;
        let current_balance = current.balance;
        let current_unlimited = current.unlimited;

        let new_balance = if let Some(balance_raw) = balance_nano_usd {
            parse_nano_usd(&balance_raw)?
        } else {
            current_balance
        };
        let new_unlimited = balance_unlimited.unwrap_or(current_unlimited);

        let now = crate::timestamps::rfc3339(Timestamp::now());
        tx.execute_raw(self.db.stmt(
            "UPDATE users SET balance_nano_usd = $1, balance_unlimited = $2, updated_at = $3 WHERE id = $4",
            vec![
                new_balance.to_string().into(),
                SeaValue::Int(Some(if new_unlimited { 1 } else { 0 })),
                now.clone().into(),
                user_id.into(),
            ],
        ))
        .await
        .map_err(|e| e.to_string())?;

        let delta = new_balance
            .checked_sub(current_balance)
            .ok_or_else(|| "balance delta overflow".to_string())?;
        let meta = adjustment_meta(actor_user_id, &current, new_balance, new_unlimited, None);

        self.insert_billing_ledger_tx(
            &tx,
            BillingLedgerEntry {
                user_id,
                kind: "admin_adjustment",
                delta_nano_usd: delta,
                balance_after_nano_usd: Some(new_balance),
                meta: &meta,
                created_at_rfc3339: &now,
            },
        )
        .await
        .map_err(|e| e.message)?;

        tx.commit().await.map_err(|e| e.to_string())?;
        self.balance_cache.invalidate(user_id);
        Ok(())
    }

    pub(crate) async fn insert_billing_ledger_tx(
        &self,
        tx: &DatabaseTransaction,
        entry: BillingLedgerEntry<'_>,
    ) -> Result<(), BillingError> {
        self.insert_ledger_entry_tx(tx, entry, None)
            .await
            .map(|_| ())
    }

    /// False means a keyed entry was already posted; the caller must not commit a second credit.
    pub(crate) async fn insert_ledger_entry_tx(
        &self,
        tx: &DatabaseTransaction,
        entry: BillingLedgerEntry<'_>,
        idempotency_key: Option<&str>,
    ) -> Result<bool, BillingError> {
        let BillingLedgerEntry {
            user_id,
            kind,
            delta_nano_usd,
            balance_after_nano_usd,
            meta,
            created_at_rfc3339,
        } = entry;
        let id = uuid::Uuid::new_v4().to_string();
        let result = tx
            .execute_raw(self.db.stmt(
                "INSERT INTO billing_ledger (id, user_id, kind, delta_nano_usd, \
             balance_after_nano_usd, meta_json, created_at, idempotency_key) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8) \
             ON CONFLICT(idempotency_key) WHERE idempotency_key IS NOT NULL DO NOTHING",
                vec![
                    id.into(),
                    user_id.into(),
                    kind.into(),
                    delta_nano_usd.to_string().into(),
                    balance_after_nano_usd.map(|v| v.to_string()).into(),
                    meta.to_string().into(),
                    created_at_rfc3339.into(),
                    idempotency_key.into(),
                ],
            ))
            .await
            .map_err(|e| BillingError::new(BillingErrorKind::Internal, e.to_string()))?;
        Ok(result.rows_affected() == 1)
    }
}
