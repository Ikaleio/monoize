//! A due time is stored with the order so a restart or an outage cannot skip
//! the last trade query. No database lock is held during the network call.

use super::*;
use crate::recharge::adapter_for;
use futures_util::{StreamExt, stream};

impl UserStore {
    async fn due_payments(&self, now: i64) -> Result<Vec<RechargeOrder>, String> {
        let rows = self
            .db
            .read()
            .query_all_raw(self.db.stmt(
                &format!(
                    "SELECT {ORDER_COLUMNS} FROM recharge_orders o \
                      WHERE next_query_at <= $1 AND status IN ('pending', 'expired') \
                      ORDER BY next_query_at, id LIMIT 32"
                ),
                vec![now.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;
        rows.iter().map(|row| order_from_row(row, false)).collect()
    }

    /// Run a bounded batch on the primary, oldest due first, including disabled channels.
    pub(crate) async fn query_due_payments(&self) {
        let now = Timestamp::now().as_second();
        let orders = match self.due_payments(now).await {
            Ok(orders) => orders,
            Err(error) => {
                tracing::error!(error, "could not load due payment queries");
                return;
            }
        };
        stream::iter(orders).for_each_concurrent(4, |order| async move {
            let next = match self.query_payment(&order, now).await {
                Ok(next) => next,
                Err(error) => {
                    tracing::warn!(order_id = order.id, error, "payment query failed");
                    Some(now + 300)
                }
            };
            if let Err(error) = self.db.write().await.execute_raw(self.db.stmt(
                "UPDATE recharge_orders SET next_query_at = $1 WHERE id = $2 \
                 AND status IN ('pending', 'expired')",
                vec![next.into(), order.id.as_str().into()],
            )).await {
                tracing::error!(order_id = order.id, %error, "could not schedule payment query");
            }
        }).await;
    }

    async fn query_payment(&self, order: &RechargeOrder, now: i64) -> Result<Option<i64>, String> {
        let channel = self
            .get_payment_channel(&order.payment_channel_id)
            .await?
            .ok_or("missing payment channel")?;
        let adapter = adapter_for(&channel.type_id).ok_or("unknown payment channel type")?;
        if let Some(event) = adapter.query_payment(order, &channel.config).await? {
            match self
                .apply_verified_notification(&channel.id, &event)
                .await?
            {
                NotifyOutcome::UnknownOrder => return Err("mismatched payment query".into()),
                NotifyOutcome::FailedRecorded => {
                    tracing::warn!(order_id = order.id, "payment query recorded a failed order");
                }
                _ => {}
            }
            if event.result != NotifyResult::Waiting {
                return Ok(None);
            }
        }
        // Allow a payment initiated just before time_expire to settle. Only a
        // verified answer after the grace period can retire an unpaid order.
        let last = crate::timestamps::parse(&order.expires_at)?.as_second() + 15 * 60;
        Ok((now < last).then_some((now + 300).min(last)))
    }
}
