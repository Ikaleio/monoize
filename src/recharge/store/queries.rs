//! Due times survive outages and restarts; only the per-channel cooldown is local
//! to the primary. Never hold a database lock during network calls.

use super::*;
use crate::recharge::adapter_for;
use futures_util::{StreamExt, future::join_all, stream};
use std::collections::HashMap;

const BATCH: usize = 32;
const RETRY: i64 = 300;

#[derive(Default)]
pub(crate) struct PaymentQueries {
    cooldowns: HashMap<String, Cooldown>,
}

struct Cooldown {
    until: i64,
    delay: i64,
}

impl PaymentQueries {
    /// Limit each channel independently so a backlog or a stalled gateway
    /// cannot occupy every worker. Disabled channels still have open orders.
    pub(crate) async fn run(&mut self, store: &UserStore) {
        let now = Timestamp::now().as_second();
        self.cooldowns.retain(|_, c| c.until + 86400 > now);
        let channels = match store.due_channels(now, 16 + self.cooldowns.len()).await {
            Ok(channels) => channels,
            Err(error) => {
                tracing::error!(error, "could not load due payment channels");
                return;
            }
        };
        let ready: Vec<_> = channels
            .into_iter()
            .filter(|id| self.cooldowns.get(id).is_none_or(|c| c.until <= now))
            .take(16)
            .collect();
        let mut jobs = stream::iter(ready)
            .map(|id| async move {
                let outcome = store.query_channel(&id, now).await;
                (id, outcome)
            })
            .buffer_unordered(4);
        while let Some((id, result)) = jobs.next().await {
            let prior = self.cooldowns.remove(&id);
            if let Err(error) = result {
                let delay = prior.map_or(RETRY, |c| (2 * c.delay).min(6 * 3600));
                tracing::warn!(channel_id = id, error, delay, "pausing payment queries");
                self.cooldowns.insert(
                    id,
                    Cooldown {
                        until: now + delay,
                        delay,
                    },
                );
            }
        }
    }
}

impl UserStore {
    async fn due_channels(&self, now: i64, limit: usize) -> Result<Vec<String>, String> {
        let rows = self
            .db
            .read()
            .query_all_raw(self.db.stmt(
                "SELECT payment_channel_id FROM recharge_orders \
             WHERE next_query_at <= $1 AND status IN ('pending', 'expired') \
             GROUP BY payment_channel_id ORDER BY MIN(next_query_at), payment_channel_id LIMIT $2",
                vec![now.into(), (limit as i64).into()],
            ))
            .await
            .map_err(|e| e.to_string())?;
        rows.iter()
            .map(|row| {
                row.try_get("", "payment_channel_id")
                    .map_err(|e| e.to_string())
            })
            .collect()
    }

    async fn due_payments(&self, id: &str, now: i64) -> Result<Vec<RechargeOrder>, String> {
        let rows = self
            .db
            .read()
            .query_all_raw(self.db.stmt(
                &format!(
                    "SELECT {ORDER_COLUMNS} FROM recharge_orders o \
                      WHERE payment_channel_id = $1 AND next_query_at <= $2 \
                      AND status IN ('pending', 'expired') ORDER BY next_query_at, id LIMIT {BATCH}"
                ),
                vec![id.into(), now.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;
        rows.iter().map(|row| order_from_row(row, false)).collect()
    }

    async fn query_channel(&self, id: &str, now: i64) -> Result<(), String> {
        let channel = self
            .get_payment_channel(id)
            .await?
            .ok_or("missing payment channel")?;
        for _ in 0..8 {
            let orders = self.due_payments(id, now).await?;
            for pair in orders.chunks(2) {
                let calls = pair.iter().map(|o| self.query_payment(o, &channel, now));
                let results = join_all(calls).await;
                let failed = results.iter().all(Result::is_err);
                for (order, result) in pair.iter().zip(results) {
                    let next = result.unwrap_or_else(|error| {
                        tracing::warn!(order_id = order.id, error, "payment query failed");
                        Some(now + RETRY)
                    });
                    self.db
                        .write()
                        .await
                        .execute_raw(self.db.stmt(
                            "UPDATE recharge_orders SET next_query_at = $1 WHERE id = $2 \
                         AND status IN ('pending', 'expired')",
                            vec![next.into(), order.id.as_str().into()],
                        ))
                        .await
                        .map_err(|e| e.to_string())?;
                }
                if failed {
                    return Err("no verified answers from payment channel".into());
                }
            }
            if orders.len() < BATCH {
                break;
            }
        }
        Ok(())
    }

    async fn query_payment(
        &self,
        order: &RechargeOrder,
        channel: &RechargeChannel,
        now: i64,
    ) -> Result<Option<i64>, String> {
        let adapter = adapter_for(&channel.type_id).ok_or("unknown payment channel type")?;
        let expiry = crate::timestamps::parse(&order.expires_at)?.as_second();
        if let Some(event) = adapter.query_payment(order, &channel.config).await? {
            if event.result == NotifyResult::Waiting {
                // A known open trade deserves longer than one never submitted.
                let stop = expiry + 86400;
                if now >= stop {
                    tracing::warn!(order_id = order.id, "payment still open a day after expiry");
                    return Ok(None);
                }
                let delay = if now < expiry + 900 { RETRY } else { 3600 };
                return Ok(Some((now + delay).min(stop)));
            }
            let outcome = self
                .apply_verified_notification(&channel.id, &event)
                .await?;
            if outcome == NotifyOutcome::UnknownOrder {
                return Err("mismatched payment query".into());
            }
            return Ok(None);
        }
        let last = expiry + 15 * 60;
        Ok((now < last).then_some((now + RETRY).min(last)))
    }
}
