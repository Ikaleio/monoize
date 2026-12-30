use super::*;

pub(crate) enum Adjustment {
    Applied(i128),
    Replayed(i128),
    KeyReused,
}

fn internal(e: impl std::fmt::Display) -> BillingError {
    BillingError::new(BillingErrorKind::Internal, e.to_string())
}

fn replay(
    row: QueryResult,
    user_id: &str,
    delta: i128,
    note: Option<&str>,
) -> Result<Adjustment, BillingError> {
    let field = |name| row.try_get::<String>("", name).map_err(internal);
    let meta: Value = serde_json::from_str(&field("meta_json")?).map_err(internal)?;
    if field("user_id")? != user_id
        || field("delta_nano_usd")? != delta.to_string()
        || meta.get("note").and_then(Value::as_str) != note
    {
        return Ok(Adjustment::KeyReused);
    }
    let balance = parse_nano_usd(&field("balance_after_nano_usd")?).map_err(internal)?;
    Ok(Adjustment::Replayed(balance))
}

impl UserStore {
    pub(crate) async fn adjust_balance_once(
        &self,
        actor: &str,
        user_id: &str,
        key: &str,
        delta: i128,
        note: Option<String>,
    ) -> Result<Adjustment, BillingError> {
        self.wait_for_balance_writes(user_id).await?;
        let tx = self.db.begin_write().await.map_err(internal)?;
        let current = self.lock_user_balance_tx(&tx, user_id).await?;
        let key = format!("admin_adjustment:{actor}:{key}");
        let prior = tx
            .query_one_raw(self.db.stmt(
                "SELECT user_id, delta_nano_usd, balance_after_nano_usd, meta_json \
             FROM billing_ledger WHERE idempotency_key = $1",
                vec![key.as_str().into()],
            ))
            .await
            .map_err(internal)?;
        if let Some(row) = prior {
            tx.rollback().await.map_err(internal)?;
            return replay(row, user_id, delta, note.as_deref());
        }

        let balance = current
            .balance
            .checked_add(delta)
            .ok_or_else(|| BillingError::new(BillingErrorKind::Overflow, "balance overflow"))?;
        let now = crate::timestamps::rfc3339(Timestamp::now());
        let meta = balances::adjustment_meta(actor, &current, balance, current.unlimited, note);
        let inserted = self
            .insert_ledger_entry_tx(
                &tx,
                BillingLedgerEntry {
                    user_id,
                    kind: "admin_adjustment",
                    delta_nano_usd: delta,
                    balance_after_nano_usd: Some(balance),
                    meta: &meta,
                    created_at_rfc3339: &now,
                },
                Some(&key),
            )
            .await?;
        // Same-user writers hold the same account lock. Only a different target
        // can claim the actor's key between the lookup and the insert.
        if !inserted {
            tx.rollback().await.map_err(internal)?;
            return Ok(Adjustment::KeyReused);
        }
        tx.execute_raw(self.db.stmt(
            "UPDATE users SET balance_nano_usd = $1, updated_at = $2 WHERE id = $3",
            vec![balance.to_string().into(), now.into(), user_id.into()],
        ))
        .await
        .map_err(internal)?;
        tx.commit().await.map_err(internal)?;
        self.balance_cache.invalidate(user_id);
        Ok(Adjustment::Applied(balance))
    }
}
