use super::*;
use crate::recharge::{Refund, RefundOutcome, RefundUpdate};

impl UserStore {
    /// Records a completed out-of-band refund for a manual channel.
    pub async fn refund_recharge_order(
        &self,
        order_id: &str,
        actor: &str,
        manual: bool,
    ) -> Result<bool, String> {
        let tx = self.db.begin_write().await.map_err(|e| e.to_string())?;
        let Some(order) = self.lock_recharge_order_tx(&tx, order_id).await? else {
            return Ok(false);
        };
        if !manual || order.channel_type_id != "epay" || order.status != "succeeded" {
            return Ok(false);
        }
        self.post_refund_delta(&tx, &order, actor, None, false)
            .await?;
        self.update_order_status_tx(&tx, order_id, "refunded", None, None)
            .await?;
        tx.commit().await.map_err(|e| e.to_string())?;
        self.balance_cache.invalidate(&order.user_id);
        Ok(true)
    }

    /// Persist the operation and reserve the funds before contacting the payment provider.
    pub(crate) async fn reserve_refund(
        &self,
        original: &RechargeOrder,
        channel: &RechargeChannel,
        actor: &str,
        payment_id: String,
    ) -> Result<Option<Refund>, String> {
        let tx = self.db.begin_write().await.map_err(|e| e.to_string())?;
        if !self
            .lock_payment_channel(&tx, &channel.id)
            .await?
            .is_some_and(|current| current.updated_at == channel.updated_at)
        {
            return Ok(None);
        }
        let Some(order) = self.lock_recharge_order_tx(&tx, &original.id).await? else {
            return Ok(None);
        };
        if !matches!(order.status.as_str(), "succeeded" | "refund_failed")
            || order.updated_at != original.updated_at
        {
            return Ok(None);
        }
        let refund = Refund {
            reference: uuid::Uuid::new_v4().simple().to_string(),
            actor: actor.to_owned(),
            payment_id,
            provider_id: None,
            started: Timestamp::now().as_second(),
        };
        let mut meta = order.meta_json.clone();
        meta["refund"] = serde_json::json!(refund);
        self.post_refund_delta(&tx, &order, actor, Some(&refund.reference), false)
            .await?;
        self.update_order_status_tx(&tx, &order.id, "refund_pending", None, Some(&meta))
            .await?;
        tx.commit().await.map_err(|e| e.to_string())?;
        self.balance_cache.invalidate(&order.user_id);
        Ok(Some(refund))
    }

    /// Reconcile an API response or signed event. A delayed failure can reverse even a
    /// previously successful Stripe refund, but never a different attempt.
    pub(crate) async fn apply_refund_update(
        &self,
        channel_id: &str,
        update: &RefundUpdate,
    ) -> Result<(), String> {
        let tx = self.db.begin_write().await.map_err(|e| e.to_string())?;
        let Some(order) = self.lock_recharge_order_tx(&tx, &update.order_id).await? else {
            return Ok(());
        };
        if order.payment_channel_id != channel_id
            || !matches!(order.status.as_str(), "refund_pending" | "refunded")
            || order.meta_json.get("refund").is_none()
        {
            return Ok(());
        }
        let mut refund = Refund::read(&order)?;
        if refund.reference != update.reference {
            return Ok(());
        }
        let provider_id = match &update.outcome {
            RefundOutcome::Review => None,
            RefundOutcome::Failed(id) => id.as_ref(),
            RefundOutcome::Succeeded(id) | RefundOutcome::Pending(id) => Some(id),
        };
        if refund.payment_id != update.payment_id
            || update.currency != order.pay_currency
            || !decimals_equal(&order.pay_amount, &update.amount)
            || (refund.provider_id.is_some() && refund.provider_id.as_ref() != provider_id)
        {
            return Err("refund does not match reserved payment".into());
        }
        let pending = order.status == "refund_pending";
        let (status, error) = match &update.outcome {
            RefundOutcome::Review if pending => ("refund_pending", Some("alipay_refund_review")),
            RefundOutcome::Pending(_) if pending && refund.provider_id.is_none() => {
                ("refund_pending", None)
            }
            RefundOutcome::Succeeded(_) if pending => {
                // The balance already excludes the hold. Finalize its classification only.
                let changed = tx.execute_raw(self.db.stmt(
                    "UPDATE billing_ledger SET kind = 'recharge_refund' WHERE user_id = $1 AND idempotency_key = $2 AND kind = 'recharge_refund_hold'",
                    vec![order.user_id.clone().into(), format!("recharge_refund:{}", refund.reference).into()]
                )).await.map_err(|e| e.to_string())?;
                if changed.rows_affected() != 1 {
                    return Err("refund reservation missing".into());
                }
                ("refunded", None)
            }
            RefundOutcome::Failed(_) => {
                self.post_refund_delta(&tx, &order, &refund.actor, Some(&refund.reference), true)
                    .await?;
                let error = match order.error_code.as_deref() {
                    Some("alipay_refund_review") => "alipay_refund_review",
                    _ => "refund_failed",
                };
                ("refund_failed", Some(error))
            }
            _ => return Ok(()),
        };
        refund.provider_id = provider_id.cloned();
        let mut meta = order.meta_json.clone();
        meta["refund"] = serde_json::json!(refund);
        self.update_order_status_tx(&tx, &order.id, status, error, Some(&meta))
            .await?;
        tx.commit().await.map_err(|e| e.to_string())?;
        self.balance_cache.invalidate(&order.user_id);
        Ok(())
    }

    async fn post_refund_delta(
        &self,
        tx: &DatabaseTransaction,
        order: &RechargeOrder,
        actor: &str,
        reference: Option<&str>,
        release: bool,
    ) -> Result<(), String> {
        let user = self
            .lock_user_balance_tx(tx, &order.user_id)
            .await
            .map_err(|e| e.message)?;
        let mut meta = ledger_meta(
            order,
            order.provider_order_id.as_deref(),
            Some((actor, reference.is_none())),
        );
        let (kind, key, delta) = if release {
            (
                "recharge_refund_release",
                "recharge_refund_release",
                order.credit_nano_usd,
            )
        } else {
            let kind = if reference.is_some() {
                "recharge_refund_hold"
            } else {
                "recharge_refund"
            };
            (
                kind,
                "recharge_refund",
                order
                    .credit_nano_usd
                    .checked_neg()
                    .ok_or("refund overflow")?,
            )
        };
        if let Some(id) = reference {
            meta["refund_reference"] = id.into();
        }
        let balance = user
            .balance
            .checked_add(delta)
            .ok_or("refund balance overflow")?;
        let now = crate::timestamps::rfc3339(Timestamp::now());
        let inserted = self
            .insert_ledger_entry_tx(
                tx,
                BillingLedgerEntry {
                    user_id: &order.user_id,
                    kind,
                    delta_nano_usd: delta,
                    balance_after_nano_usd: Some(balance),
                    meta: &meta,
                    created_at_rfc3339: &now,
                },
                Some(&format!("{key}:{}", reference.unwrap_or(&order.id))),
            )
            .await
            .map_err(|error| error.message)?;
        if !inserted {
            return Err("duplicate refund posting".into());
        }
        tx.execute_raw(self.db.stmt(
            "UPDATE users SET balance_nano_usd = $1, updated_at = $2 WHERE id = $3",
            vec![
                balance.to_string().into(),
                now.into(),
                order.user_id.clone().into(),
            ],
        ))
        .await
        .map_err(|e| e.to_string())?;
        Ok(())
    }
}
