use super::*;

impl UserStore {
    pub(crate) async fn redeem_code(
        &self,
        user: &User,
        code: &str,
    ) -> Result<CodeGrant, CodeError> {
        self.wait_for_balance_writes(&user.id).await?;
        let tx = self.db.begin_write().await?;
        let locked = self.lock_user_balance_tx(&tx, &user.id).await?;
        let row = self.lock_code_tx(&tx, CodeKind::Redemption, code).await?;
        // Sample time after locks: a competing grant may have committed while we waited.
        let now = Timestamp::now();
        let grant = self
            .apply_locked_code_tx(&tx, user, locked.balance, CodeKind::Redemption, row, now)
            .await?;
        tx.commit().await?;
        self.invalidate_code_grant(&user.id);
        Ok(grant)
    }

    pub(in crate::users::store) fn invalidate_code_grant(&self, user_id: &str) {
        self.balance_cache.invalidate(user_id);
        self.plan_access.invalidate(user_id);
        self.plan_capacity.invalidate(user_id);
        self.api_key_cache.invalidate_by_user_id(user_id);
    }

    async fn query_code_on(
        &self,
        conn: &impl ConnectionTrait,
        kind: CodeKind,
        code: &str,
        for_update: bool,
    ) -> Result<QueryResult, CodeError> {
        let code = code.trim();
        if code.is_empty() || code.len() > 64 {
            return Err(CodeError::Invalid);
        }
        let lock = if for_update && self.db.is_postgres() {
            " FOR UPDATE"
        } else {
            ""
        };
        let sql = format!(
            "SELECT * FROM {} WHERE code = $1 OR replace(code, '-', '') = $1{lock}",
            kind.table()
        );
        let row = conn
            .query_one_raw(self.db.stmt(&sql, vec![code.to_ascii_uppercase().into()]))
            .await?
            .ok_or(CodeError::Invalid)?;
        if !decode_required_bool(&row, "enabled")? {
            return Err(CodeError::Invalid);
        }
        Ok(row)
    }

    async fn lock_code_tx(
        &self,
        tx: &DatabaseTransaction,
        kind: CodeKind,
        code: &str,
    ) -> Result<QueryResult, CodeError> {
        self.query_code_on(tx, kind, code, true).await
    }

    pub(in crate::users::store) async fn check_usable_invite_on(
        &self,
        conn: &impl ConnectionTrait,
        code: &str,
        for_update: bool,
    ) -> Result<(QueryResult, Timestamp), CodeError> {
        let row = self
            .query_code_on(conn, CodeKind::Invite, code, for_update)
            .await?;
        let now = Timestamp::now();
        let now_raw = crate::timestamps::rfc3339(now);
        let expires: Option<String> = row.try_get("", "expires_at")?;
        if expires.as_ref().is_some_and(|expiry| expiry <= &now_raw) {
            return Err(CodeError::Expired);
        }
        let max_uses: Option<i64> = row.try_get("", "max_uses")?;
        let used_count: i64 = row.try_get("", "used_count")?;
        if max_uses.is_some_and(|limit| used_count >= limit) {
            return Err(CodeError::Exhausted);
        }
        Ok((row, now))
    }

    pub(in crate::users::store) async fn lock_usable_invite_tx(
        &self,
        tx: &DatabaseTransaction,
        code: &str,
    ) -> Result<(QueryResult, Timestamp), CodeError> {
        self.check_usable_invite_on(tx, code, true).await
    }

    async fn take_code_use_tx(
        &self,
        tx: &DatabaseTransaction,
        kind: CodeKind,
        id: &str,
        user: &User,
        now: &str,
    ) -> Result<(), CodeError> {
        let (uses, key) = kind.uses();
        let recorded = tx
            .execute_raw(self.db.stmt(
                &format!(
                    "INSERT INTO {uses} ({key}, user_id, username, created_at) \
                      VALUES ($1, $2, $3, $4) ON CONFLICT ({key}, user_id) DO NOTHING"
                ),
                vec![
                    id.into(),
                    user.id.as_str().into(),
                    user.username.as_str().into(),
                    now.into(),
                ],
            ))
            .await?;
        if recorded.rows_affected() == 0 {
            return Err(CodeError::AlreadyUsed);
        }
        let limit = kind.limit();
        let updated = tx
            .execute_raw(self.db.stmt(
                &format!(
                    "UPDATE {} SET used_count = used_count + 1 \
                      WHERE id = $1 AND ({limit} IS NULL OR used_count < {limit})",
                    kind.table()
                ),
                vec![id.into()],
            ))
            .await?;
        if updated.rows_affected() == 0 {
            return Err(CodeError::Exhausted);
        }
        Ok(())
    }

    pub(in crate::users::store) async fn apply_locked_code_tx(
        &self,
        tx: &DatabaseTransaction,
        user: &User,
        starting_balance: i128,
        kind: CodeKind,
        row: QueryResult,
        now: Timestamp,
    ) -> Result<CodeGrant, CodeError> {
        let now_raw = crate::timestamps::rfc3339(now);
        let expires: Option<String> = row.try_get("", "expires_at")?;
        if expires.as_ref().is_some_and(|expiry| expiry <= &now_raw) {
            return Err(CodeError::Expired);
        }
        let id: String = row.try_get("", "id")?;
        self.take_code_use_tx(tx, kind, &id, user, &now_raw).await?;
        let plan_id: Option<String> = row.try_get("", "plan_id")?;
        let plan = if let Some(plan_id) = plan_id.as_deref() {
            let duration = row.try_get("", "plan_duration_seconds")?;
            Some(
                self.grant_code_plan_tx(tx, &user.id, plan_id, duration, now)
                    .await?,
            )
        } else {
            None
        };
        let group_ids = match kind {
            CodeKind::Invite => invite_groups(&row)?,
            CodeKind::Redemption => Vec::new(),
        };
        if !group_ids.is_empty() {
            self.replace_user_groups_tx(tx, &user.id, &group_ids)
                .await?;
        }
        let credit_nano_usd: String = row.try_get("", "credit_nano_usd")?;
        let credit = parse_nano_usd(&credit_nano_usd)?;
        let balance = starting_balance
            .checked_add(credit)
            .ok_or(CodeError::BalanceOverflow)?;
        let balance_nano_usd = balance.to_string();
        if credit != 0 {
            tx.execute_raw(self.db.stmt(
                "UPDATE users SET balance_nano_usd = $1, updated_at = $2 WHERE id = $3",
                vec![
                    balance_nano_usd.as_str().into(),
                    now_raw.as_str().into(),
                    user.id.as_str().into(),
                ],
            ))
            .await?;
        }
        self.insert_billing_ledger_tx(
            tx,
            BillingLedgerEntry {
                user_id: &user.id,
                kind: match kind {
                    CodeKind::Invite => "invite",
                    CodeKind::Redemption => "redemption",
                },
                delta_nano_usd: credit,
                balance_after_nano_usd: Some(balance),
                meta: &serde_json::json!({
                    "code_id": id,
                    "plan_id": plan_id,
                    "plan_name": plan.as_ref().map(|p| &p.name),
                    "expires_at": plan.as_ref().map(|p| &p.expires_at),
                }),
                created_at_rfc3339: &now_raw,
            },
        )
        .await?;
        Ok(CodeGrant {
            credit_nano_usd,
            credit_usd: format_nano_to_usd(credit),
            group_ids,
            plan,
            balance_nano_usd,
            balance_usd: format_nano_to_usd(balance),
        })
    }
}
