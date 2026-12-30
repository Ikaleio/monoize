//! Due times survive outages and restarts; only the per-channel cooldown is local
//! to the primary. Never hold a database lock during network calls.

use super::*;
use crate::recharge::{QueryError, adapter_for};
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
    channel_version: String,
}

enum ChannelResult {
    Complete,
    Unavailable,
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
            .filter(|(id, version)| {
                self.cooldowns
                    .get(id)
                    .is_none_or(|c| c.until <= now || c.channel_version != *version)
            })
            .take(16)
            .collect();
        let mut jobs = stream::iter(ready)
            .map(|(id, version)| async move {
                let outcome = store.query_channel(&id, now).await;
                (id, version, outcome)
            })
            .buffer_unordered(4);
        while let Some((id, version, result)) = jobs.next().await {
            let prior = self.cooldowns.remove(&id);
            match result {
                Ok(ChannelResult::Complete) => {}
                Err(error) => {
                    tracing::error!(channel_id = id, error, "could not process payment queries")
                }
                Ok(ChannelResult::Unavailable) => {
                    let delay = prior
                        .filter(|c| c.channel_version == version)
                        .map_or(RETRY, |c| (2 * c.delay).min(6 * 3600));
                    tracing::warn!(channel_id = id, delay, "pausing payment queries");
                    self.cooldowns.insert(
                        id,
                        Cooldown {
                            until: now + delay,
                            delay,
                            channel_version: version,
                        },
                    );
                }
            }
        }
    }
}

impl UserStore {
    async fn due_channels(&self, now: i64, limit: usize) -> Result<Vec<(String, String)>, String> {
        let rows = self.db.read().query_all_raw(self.db.stmt(
            "SELECT c.id, c.updated_at FROM payment_channels c JOIN recharge_orders o \
             ON c.id = o.payment_channel_id WHERE o.next_query_at <= $1 AND o.status IN ('pending', 'expired') \
             GROUP BY c.id, c.updated_at ORDER BY MIN(o.next_query_at), c.id LIMIT $2",
            vec![now.into(), (limit as i64).into()],
        )).await.map_err(|e| e.to_string())?;
        rows.iter()
            .map(|row| {
                Ok((
                    row.try_get("", "id").map_err(|e| e.to_string())?,
                    row.try_get("", "updated_at").map_err(|e| e.to_string())?,
                ))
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

    async fn query_channel(&self, id: &str, now: i64) -> Result<ChannelResult, String> {
        let channel = self
            .get_payment_channel(id)
            .await?
            .ok_or("missing payment channel")?;
        let adapter = adapter_for(&channel.type_id).ok_or("unknown payment channel type")?;
        for _ in 0..8 {
            let orders = self.due_payments(id, now).await?;
            for pair in orders.chunks(2) {
                let calls = pair
                    .iter()
                    .map(|o| adapter.query_payment(o, &channel.config));
                let results = join_all(calls).await;
                let pause = results
                    .iter()
                    .all(|r| matches!(r, Err(QueryError::Request(_))));
                for (order, result) in pair.iter().zip(results) {
                    let next = match result {
                        Err(QueryError::Request(error)) => {
                            tracing::warn!(order_id = order.id, error, "payment query failed");
                            // Due again at once, so that a corrected key resumes them. Behind the
                            // other due orders, so that two bad ones cannot block the channel.
                            Some(if pause { now } else { now + RETRY })
                        }
                        other => self.apply_query_result(order, other, now).await?,
                    };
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
                if pause {
                    return Ok(ChannelResult::Unavailable);
                }
            }
            if orders.len() < BATCH {
                break;
            }
        }
        Ok(ChannelResult::Complete)
    }

    async fn apply_query_result(
        &self,
        order: &RechargeOrder,
        result: Result<Option<VerifiedNotification>, QueryError>,
        now: i64,
    ) -> Result<Option<i64>, String> {
        let expiry = crate::timestamps::parse(&order.expires_at)?.as_second();
        let stop = expiry + 86400;
        let reason = match result {
            Ok(None) => {
                let last = expiry + 15 * 60;
                return Ok((now < last).then_some((now + RETRY).min(last)));
            }
            Ok(Some(event)) if event.result == NotifyResult::Waiting => {
                if now >= stop {
                    tracing::warn!(order_id = order.id, "payment still open a day after expiry");
                    return Ok(None);
                }
                let delay = if now < expiry + 900 { RETRY } else { 3600 };
                return Ok(Some((now + delay).min(stop)));
            }
            Ok(Some(event)) => {
                let outcome = self
                    .apply_verified_notification(&order.payment_channel_id, &event)
                    .await?;
                if outcome != NotifyOutcome::UnknownOrder {
                    return Ok(None);
                }
                "mismatched payment query".to_string()
            }
            Err(error) => error.message(),
        };
        let next = (now < stop).then_some((now + RETRY).min(stop));
        if next.is_none() {
            tracing::warn!(
                order_id = order.id,
                reason,
                "payment query stopped; check the trade manually"
            );
        } else {
            tracing::warn!(order_id = order.id, reason, "payment query rejected");
        }
        Ok(next)
    }
}
