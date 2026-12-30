//! A refund reference survives timeouts, concurrent callbacks and process restarts.

use super::{RechargeChannel, RechargeOrder, adapter_for, store::OrderListFilter};
use crate::users::UserStore;
use serde::{Deserialize, Serialize};

/// One authorized full refund. Only a confirmed failure permits a new reference.
#[derive(Clone, Deserialize, Serialize)]
pub struct Refund {
    pub reference: String,
    pub actor: String,
    pub payment_id: String,
    pub provider_id: Option<String>,
    pub started: i64,
}

/// A transport error is never a confirmed failure.
pub enum RefundOutcome {
    Pending(String),
    /// The provider may already have returned funds outside this reservation.
    Review,
    Succeeded(String),
    Failed(Option<String>),
}

/// The fields that tie a refund result to the original payment and reservation.
pub struct RefundUpdate {
    pub order_id: String,
    pub reference: String,
    pub payment_id: String,
    pub amount: String,
    pub currency: String,
    pub outcome: RefundOutcome,
}

impl Refund {
    pub(crate) fn read(order: &RechargeOrder) -> Result<Self, String> {
        serde_json::from_value(order.meta_json["refund"].clone()).map_err(|e| e.to_string())
    }
}

pub(super) async fn sync(
    store: &UserStore,
    order: &RechargeOrder,
    refund: &Refund,
    channel: &RechargeChannel,
) -> Result<(), String> {
    let adapter = adapter_for(&channel.type_id).ok_or("unsupported refund channel")?;
    let outcome = adapter.refund(order, refund, &channel.config).await?;
    let update = RefundUpdate {
        order_id: order.id.clone(),
        reference: refund.reference.clone(),
        payment_id: refund.payment_id.clone(),
        currency: order.pay_currency.clone(),
        amount: order.pay_amount.clone(),
        outcome,
    };
    store.apply_refund_update(&channel.id, &update).await
}

async fn refresh(store: &UserStore, order: RechargeOrder) -> Result<(), String> {
    let refund = Refund::read(&order)?;
    // The first request may still be waiting on its HTTP response.
    if jiff::Timestamp::now().as_second() - refund.started < 60 {
        return Ok(());
    }
    let channel = store
        .get_payment_channel(&order.payment_channel_id)
        .await?
        .ok_or("missing refund channel")?;
    sync(store, &order, &refund, &channel).await
}

/// Resume pending work on the primary, including calls whose replies were lost.
pub(crate) async fn reconcile_refunds(store: &UserStore) {
    use futures_util::{StreamExt, stream};
    let mut filter = OrderListFilter {
        status: Some("refund_pending".into()),
        limit: 64,
        ..Default::default()
    };
    loop {
        let (orders, total) = match store.list_recharge_orders(&filter).await {
            Ok(page) => page,
            Err(error) => {
                tracing::error!(error, "could not load pending refunds");
                return;
            }
        };
        filter.offset += filter.limit;
        stream::iter(orders)
            .for_each_concurrent(4, |order| async move {
                let order_id = order.id.clone();
                if let Err(error) = refresh(store, order).await {
                    tracing::warn!(order_id, error, "refund still pending");
                }
            })
            .await;
        if filter.offset >= total.max(0) as u64 {
            return;
        }
    }
}
