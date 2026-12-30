//! Recharge storage layer (`recharge-system.spec.md` §3, §6, §7, §8, §9).
//! Every balance mutation runs on the billing write path
//! (`user-billing-and-model-metadata.spec.md` §6a): the single-connection
//! write pool on SQLite, `SELECT ... FOR UPDATE` row locks on PostgreSQL.

mod queries;
pub(crate) use queries::PaymentQueries;
mod transactions;

use crate::recharge::amount::decimals_equal;
use crate::recharge::{NotifyResult, VerifiedNotification};
use crate::users::UserStore;
use jiff::Timestamp;
use sea_orm::{ConnectionTrait, DatabaseTransaction, QueryResult, Value as SeaValue};
use serde_json::Value;

#[derive(Debug, Clone)]
pub struct RechargeChannel {
    pub id: String,
    pub name: String,
    pub type_id: String,
    pub enabled: bool,
    pub currency: String,
    pub usd_rate: String,
    pub min_credit_usd: String,
    pub max_credit_usd: String,
    pub config: Value,
    pub sort_order: i32,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct RechargeOrder {
    pub id: String,
    pub user_id: String,
    pub payment_channel_id: String,
    pub channel_type_id: String,
    pub channel_name: String,
    pub status: String,
    pub credit_nano_usd: i128,
    pub pay_currency: String,
    pub pay_amount: String,
    pub usd_rate: String,
    pub provider_order_id: Option<String>,
    pub error_code: Option<String>,
    pub paid_at: Option<String>,
    pub expires_at: String,
    pub meta_json: Value,
    pub created_at: String,
    pub updated_at: String,
    /// Joined `users.username`; `None` after user deletion (RC-A3).
    pub username: Option<String>,
}

#[derive(Debug, Clone)]
pub struct LedgerEntry {
    pub id: String,
    pub user_id: String,
    pub username: Option<String>,
    pub kind: String,
    pub delta_nano_usd: i128,
    pub balance_after_nano_usd: Option<i128>,
    pub meta_json: Value,
    pub created_at: String,
}

/// Outcome of `apply_verified_notification`, mapped by the handler onto the
/// adapter's RC-P2 ack vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotifyOutcome {
    Credited,
    Duplicate,
    FailedRecorded,
    UnknownOrder,
}

#[derive(Debug, Clone, Default)]
pub struct OrderListFilter {
    pub user_id: Option<String>,
    pub status: Option<String>,
    pub username: Option<String>,
    pub limit: u64,
    pub offset: u64,
}

#[derive(Debug, Clone, Default)]
pub struct LedgerListFilter {
    pub user_id: Option<String>,
    pub kinds: Option<Vec<String>>,
    pub username: Option<String>,
    pub limit: u64,
    pub offset: u64,
}

#[derive(Debug)]
pub enum ChannelWriteError {
    InUse,
    NameExists,
    Internal(String),
}

fn channel_from_row(row: &QueryResult) -> Result<RechargeChannel, String> {
    let config_raw: String = row.try_get("", "config_json").map_err(|e| e.to_string())?;
    Ok(RechargeChannel {
        id: row.try_get("", "id").map_err(|e| e.to_string())?,
        name: row.try_get("", "name").map_err(|e| e.to_string())?,
        type_id: row.try_get("", "type_id").map_err(|e| e.to_string())?,
        enabled: row
            .try_get::<i32>("", "enabled")
            .map_err(|e| e.to_string())?
            == 1,
        currency: row.try_get("", "currency").map_err(|e| e.to_string())?,
        usd_rate: row.try_get("", "usd_rate").map_err(|e| e.to_string())?,
        min_credit_usd: row
            .try_get("", "min_credit_usd")
            .map_err(|e| e.to_string())?,
        max_credit_usd: row
            .try_get("", "max_credit_usd")
            .map_err(|e| e.to_string())?,
        config: serde_json::from_str(&config_raw).unwrap_or(Value::Null),
        sort_order: row.try_get("", "sort_order").map_err(|e| e.to_string())?,
        created_at: row.try_get("", "created_at").map_err(|e| e.to_string())?,
        updated_at: row.try_get("", "updated_at").map_err(|e| e.to_string())?,
    })
}

fn order_from_row(row: &QueryResult, with_username: bool) -> Result<RechargeOrder, String> {
    let credit_raw: String = row
        .try_get("", "credit_nano_usd")
        .map_err(|e| e.to_string())?;
    let meta_raw: String = row.try_get("", "meta_json").map_err(|e| e.to_string())?;
    Ok(RechargeOrder {
        id: row.try_get("", "id").map_err(|e| e.to_string())?,
        user_id: row.try_get("", "user_id").map_err(|e| e.to_string())?,
        payment_channel_id: row
            .try_get("", "payment_channel_id")
            .map_err(|e| e.to_string())?,
        channel_type_id: row
            .try_get("", "channel_type_id")
            .map_err(|e| e.to_string())?,
        channel_name: row.try_get("", "channel_name").map_err(|e| e.to_string())?,
        status: row.try_get("", "status").map_err(|e| e.to_string())?,
        credit_nano_usd: credit_raw
            .parse::<i128>()
            .map_err(|_| "invalid stored credit_nano_usd".to_string())?,
        pay_currency: row.try_get("", "pay_currency").map_err(|e| e.to_string())?,
        pay_amount: row.try_get("", "pay_amount").map_err(|e| e.to_string())?,
        usd_rate: row.try_get("", "usd_rate").map_err(|e| e.to_string())?,
        provider_order_id: row
            .try_get("", "provider_order_id")
            .map_err(|e| e.to_string())?,
        error_code: row.try_get("", "error_code").map_err(|e| e.to_string())?,
        paid_at: row.try_get("", "paid_at").map_err(|e| e.to_string())?,
        expires_at: row.try_get("", "expires_at").map_err(|e| e.to_string())?,
        meta_json: serde_json::from_str(&meta_raw)
            .unwrap_or_else(|_| Value::Object(Default::default())),
        created_at: row.try_get("", "created_at").map_err(|e| e.to_string())?,
        updated_at: row.try_get("", "updated_at").map_err(|e| e.to_string())?,
        username: if with_username {
            row.try_get("", "username").ok()
        } else {
            None
        },
    })
}

const ORDER_COLUMNS: &str = "o.id, o.user_id, o.payment_channel_id, o.channel_type_id, \
    o.channel_name, o.status, o.credit_nano_usd, o.pay_currency, o.pay_amount, o.usd_rate, \
    o.provider_order_id, o.error_code, o.paid_at, o.expires_at, o.meta_json, o.created_at, \
    o.updated_at";

impl UserStore {
    // ------------------------------------------------------------------
    // Payment channels (§3.1, §9.2)
    // ------------------------------------------------------------------

    pub async fn list_payment_channels(
        &self,
        enabled_only: bool,
    ) -> Result<Vec<RechargeChannel>, String> {
        let filter = if enabled_only {
            "WHERE enabled = 1"
        } else {
            ""
        };
        let rows = self
            .db
            .read()
            .query_all_raw(self.db.stmt(
                &format!(
                    "SELECT * FROM payment_channels {filter} \
                     ORDER BY sort_order ASC, created_at ASC"
                ),
                vec![],
            ))
            .await
            .map_err(|e| e.to_string())?;
        rows.iter().map(channel_from_row).collect()
    }

    pub async fn get_payment_channel(&self, id: &str) -> Result<Option<RechargeChannel>, String> {
        let row = self
            .db
            .read()
            .query_one_raw(self.db.stmt(
                "SELECT * FROM payment_channels WHERE id = $1",
                vec![id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;
        row.as_ref().map(channel_from_row).transpose()
    }

    pub async fn create_payment_channel(
        &self,
        channel: &RechargeChannel,
    ) -> Result<(), ChannelWriteError> {
        let write = self.db.write().await;
        let result = write
            .execute_raw(self.db.stmt(
                "INSERT INTO payment_channels (id, name, type_id, enabled, currency, usd_rate, \
                 min_credit_usd, max_credit_usd, config_json, sort_order, created_at, updated_at) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
                vec![
                    channel.id.clone().into(),
                    channel.name.clone().into(),
                    channel.type_id.clone().into(),
                    SeaValue::Int(Some(if channel.enabled { 1 } else { 0 })),
                    channel.currency.clone().into(),
                    channel.usd_rate.clone().into(),
                    channel.min_credit_usd.clone().into(),
                    channel.max_credit_usd.clone().into(),
                    channel.config.to_string().into(),
                    SeaValue::Int(Some(channel.sort_order)),
                    channel.created_at.clone().into(),
                    channel.updated_at.clone().into(),
                ],
            ))
            .await;
        map_channel_write(result.map(|_| ()))
    }

    pub async fn update_payment_channel(
        &self,
        channel: &RechargeChannel,
    ) -> Result<(), ChannelWriteError> {
        let write = self.db.write().await;
        let result = write
            .execute_raw(self.db.stmt(
                "UPDATE payment_channels SET name = $1, enabled = $2, usd_rate = $3, \
                 min_credit_usd = $4, max_credit_usd = $5, config_json = $6, sort_order = $7, \
                 updated_at = $8 WHERE id = $9",
                vec![
                    channel.name.clone().into(),
                    SeaValue::Int(Some(if channel.enabled { 1 } else { 0 })),
                    channel.usd_rate.clone().into(),
                    channel.min_credit_usd.clone().into(),
                    channel.max_credit_usd.clone().into(),
                    channel.config.to_string().into(),
                    SeaValue::Int(Some(channel.sort_order)),
                    channel.updated_at.clone().into(),
                    channel.id.clone().into(),
                ],
            ))
            .await;
        map_channel_write(result.map(|_| ()))
    }

    // An order and its refund depend on the channel credentials until they settle.
    async fn lock_payment_channel(
        &self,
        tx: &DatabaseTransaction,
        id: &str,
    ) -> Result<Option<RechargeChannel>, String> {
        let lock = if self.db.is_postgres() {
            " FOR UPDATE"
        } else {
            ""
        };
        let row = tx
            .query_one_raw(self.db.stmt(
                &format!("SELECT * FROM payment_channels WHERE id = $1{lock}"),
                vec![id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;
        row.as_ref().map(channel_from_row).transpose()
    }

    /// Keep the callback and refund credentials available for in-flight orders.
    pub async fn delete_payment_channel(&self, id: &str) -> Result<bool, ChannelWriteError> {
        let internal = |e: sea_orm::DbErr| ChannelWriteError::Internal(e.to_string());
        let tx = self.db.begin_write().await.map_err(internal)?;
        if self
            .lock_payment_channel(&tx, id)
            .await
            .map_err(ChannelWriteError::Internal)?
            .is_none()
        {
            return Ok(false);
        }
        let in_use = tx.query_one_raw(self.db.stmt(
            "SELECT id FROM recharge_orders WHERE payment_channel_id = $1 AND \
             (status IN ('pending','refund_pending') OR (status = 'expired' AND next_query_at IS NOT NULL)) LIMIT 1",
            vec![id.into()]
        )).await.map_err(internal)?;
        if in_use.is_some() {
            return Err(ChannelWriteError::InUse);
        }
        tx.execute_raw(self.db.stmt(
            "DELETE FROM payment_channels WHERE id = $1",
            vec![id.into()],
        ))
        .await
        .map_err(internal)?;
        tx.commit().await.map_err(internal)?;
        Ok(true)
    }

    // ------------------------------------------------------------------
    // Orders (§3.2, §5, §9.1)
    // ------------------------------------------------------------------

    pub async fn count_pending_orders(&self, user_id: &str) -> Result<i64, String> {
        let row = self
            .db
            .read()
            .query_one_raw(self.db.stmt(
                "SELECT COUNT(*) AS pending_count FROM recharge_orders \
                 WHERE user_id = $1 AND status = 'pending'",
                vec![user_id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "count query returned no row".to_string())?;
        row.try_get::<i64>("", "pending_count")
            .map_err(|e| e.to_string())
    }

    pub async fn insert_recharge_order(&self, order: &RechargeOrder) -> Result<(), String> {
        let write = self.db.write().await;
        self.insert_recharge_order_on(&*write, order).await
    }

    async fn insert_recharge_order_on<C: ConnectionTrait>(
        &self,
        connection: &C,
        order: &RechargeOrder,
    ) -> Result<(), String> {
        let next_query = crate::recharge::adapter_for(&order.channel_type_id)
            .filter(|adapter| adapter.supports_query())
            .map(|_| Timestamp::now().as_second() + 60);
        connection
            .execute_raw(self.db.stmt(
                "INSERT INTO recharge_orders (id, user_id, payment_channel_id, channel_type_id, \
                 channel_name, status, credit_nano_usd, pay_currency, pay_amount, usd_rate, \
                 provider_order_id, error_code, paid_at, expires_at, meta_json, created_at, \
                 updated_at, next_query_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, \
                 $14, $15, $16, $17, $18)",
                vec![
                    order.id.clone().into(),
                    order.user_id.clone().into(),
                    order.payment_channel_id.clone().into(),
                    order.channel_type_id.clone().into(),
                    order.channel_name.clone().into(),
                    order.status.clone().into(),
                    order.credit_nano_usd.to_string().into(),
                    order.pay_currency.clone().into(),
                    order.pay_amount.clone().into(),
                    order.usd_rate.clone().into(),
                    order.provider_order_id.clone().into(),
                    order.error_code.clone().into(),
                    order.paid_at.clone().into(),
                    order.expires_at.clone().into(),
                    order.meta_json.to_string().into(),
                    order.created_at.clone().into(),
                    order.updated_at.clone().into(),
                    next_query.into(),
                ],
            ))
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// RC-O3: serialize the per-user pending-count check with insertion.
    pub async fn insert_recharge_order_under_limit(
        &self,
        order: &RechargeOrder,
        max_pending: i64,
    ) -> Result<bool, String> {
        let tx = self
            .db
            .begin_write()
            .await
            .map_err(|error| error.to_string())?;
        if !self
            .lock_payment_channel(&tx, &order.payment_channel_id)
            .await?
            .is_some_and(|channel| channel.enabled)
        {
            return Err("payment channel no longer available".into());
        }
        let lock_suffix = if self.db.is_postgres() {
            " FOR UPDATE"
        } else {
            ""
        };
        if tx
            .query_one_raw(self.db.stmt(
                &format!("SELECT id FROM users WHERE id = $1{lock_suffix}"),
                vec![order.user_id.clone().into()],
            ))
            .await
            .map_err(|error| error.to_string())?
            .is_none()
        {
            tx.rollback().await.map_err(|error| error.to_string())?;
            return Err("user not found".to_string());
        }
        let pending: i64 = tx
            .query_one_raw(self.db.stmt(
                "SELECT COUNT(*) AS pending_count FROM recharge_orders WHERE user_id = $1 AND status = 'pending'",
                vec![order.user_id.clone().into()],
            ))
            .await
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "count query returned no row".to_string())?
            .try_get("", "pending_count")
            .map_err(|error| error.to_string())?;
        if pending >= max_pending {
            tx.rollback().await.map_err(|error| error.to_string())?;
            return Ok(false);
        }
        self.insert_recharge_order_on(&*tx, order).await?;
        tx.commit().await.map_err(|error| error.to_string())?;
        Ok(true)
    }

    /// RC-T1: persist the provider-assigned id before the create response.
    pub async fn set_order_provider_id(
        &self,
        order_id: &str,
        provider_order_id: &str,
    ) -> Result<(), String> {
        let write = self.db.write().await;
        write
            .execute_raw(self.db.stmt(
                "UPDATE recharge_orders SET provider_order_id = $1, updated_at = $2 WHERE id = $3",
                vec![
                    provider_order_id.into(),
                    crate::timestamps::rfc3339(Timestamp::now()).into(),
                    order_id.into(),
                ],
            ))
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// RC-O8 / RC-N9: transition an order to terminal `failed`.
    pub async fn mark_order_failed(&self, order_id: &str, error_code: &str) -> Result<(), String> {
        let write = self.db.write().await;
        write
            .execute_raw(self.db.stmt(
                "UPDATE recharge_orders SET status = 'failed', error_code = $1, updated_at = $2 \
                 WHERE id = $3",
                vec![
                    error_code.into(),
                    crate::timestamps::rfc3339(Timestamp::now()).into(),
                    order_id.into(),
                ],
            ))
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub async fn get_recharge_order(
        &self,
        order_id: &str,
    ) -> Result<Option<RechargeOrder>, String> {
        let row = self
            .db
            .read()
            .query_one_raw(self.db.stmt(
                &format!(
                    "SELECT {ORDER_COLUMNS}, u.username FROM recharge_orders o \
                     LEFT JOIN users u ON u.id = o.user_id WHERE o.id = $1"
                ),
                vec![order_id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;
        row.as_ref()
            .map(|row| order_from_row(row, true))
            .transpose()
    }

    async fn billing_page(
        &self,
        columns: &str,
        source: &str,
        alias: &str,
        mut conditions: Vec<String>,
        mut values: Vec<SeaValue>,
        (username, limit, offset): (&Option<String>, u64, u64),
    ) -> Result<(Vec<QueryResult>, i64), String> {
        if let Some(username) = username {
            values.push(username.clone().into());
            conditions.push(format!("u.username = ${}", values.len()));
        }
        let where_clause = if conditions.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", conditions.join(" AND "))
        };

        let user_column = format!("{alias}.user_id");
        let total_row = self
            .db
            .read()
            .query_one_raw(self.db.stmt(
                &format!(
                    "SELECT COUNT(*) AS total FROM {source} \
                     LEFT JOIN users u ON u.id = {user_column} {where_clause}"
                ),
                values.clone(),
            ))
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "count query returned no row".to_string())?;
        let total: i64 = total_row.try_get("", "total").map_err(|e| e.to_string())?;

        let mut page_values = values;
        page_values.push(SeaValue::BigUnsigned(Some(limit)));
        let limit_index = page_values.len();
        page_values.push(SeaValue::BigUnsigned(Some(offset)));
        let offset_index = page_values.len();
        let rows = self.db.read().query_all_raw(self.db.stmt(&format!("SELECT {columns} FROM {source} LEFT JOIN users u ON u.id = {user_column} {where_clause} ORDER BY {alias}.created_at DESC, {alias}.id DESC LIMIT ${limit_index} OFFSET ${offset_index}"),page_values)).await.map_err(|e|e.to_string())?;
        Ok((rows, total))
    }

    pub async fn list_recharge_orders(
        &self,
        filter: &OrderListFilter,
    ) -> Result<(Vec<RechargeOrder>, i64), String> {
        let mut conditions: Vec<String> = Vec::new();
        let mut values: Vec<SeaValue> = Vec::new();
        if let Some(user_id) = &filter.user_id {
            values.push(user_id.clone().into());
            conditions.push(format!("o.user_id = ${}", values.len()));
        }
        if let Some(status) = &filter.status {
            values.push(status.clone().into());
            conditions.push(format!("o.status = ${}", values.len()));
        }
        let (rows, total) = self
            .billing_page(
                &format!("{ORDER_COLUMNS}, u.username"),
                "recharge_orders o",
                "o",
                conditions,
                values,
                (&filter.username, filter.limit, filter.offset),
            )
            .await?;
        let orders = rows
            .iter()
            .map(|row| order_from_row(row, true))
            .collect::<Result<Vec<_>, _>>()?;
        Ok((orders, total))
    }

    // ------------------------------------------------------------------
    // Ledger read surface (§9.1 RC-A5)
    // ------------------------------------------------------------------

    pub async fn list_billing_ledger(
        &self,
        filter: &LedgerListFilter,
    ) -> Result<(Vec<LedgerEntry>, i64), String> {
        let mut conditions: Vec<String> = Vec::new();
        let mut values: Vec<SeaValue> = Vec::new();
        if let Some(user_id) = &filter.user_id {
            values.push(user_id.clone().into());
            conditions.push(format!("l.user_id = ${}", values.len()));
        }
        if let Some(kinds) = &filter.kinds {
            if kinds.is_empty() {
                return Ok((Vec::new(), 0));
            }
            let placeholders = kinds
                .iter()
                .map(|kind| {
                    values.push(kind.clone().into());
                    format!("${}", values.len())
                })
                .collect::<Vec<_>>()
                .join(", ");
            conditions.push(format!("l.kind IN ({placeholders})"));
        }
        let (rows,total)=self.billing_page("l.id, l.user_id, l.kind, l.delta_nano_usd, l.balance_after_nano_usd, l.meta_json, l.created_at, u.username", "billing_ledger l","l",conditions,values,(&filter.username,filter.limit,filter.offset)).await?;
        let entries = rows
            .iter()
            .map(|row| {
                let delta_raw: String = row
                    .try_get("", "delta_nano_usd")
                    .map_err(|e| e.to_string())?;
                let balance_after_raw: Option<String> = row
                    .try_get("", "balance_after_nano_usd")
                    .map_err(|e| e.to_string())?;
                let meta_raw: String = row.try_get("", "meta_json").map_err(|e| e.to_string())?;
                Ok(LedgerEntry {
                    id: row
                        .try_get("", "id")
                        .map_err(|e: sea_orm::DbErr| e.to_string())?,
                    user_id: row.try_get("", "user_id").map_err(|e| e.to_string())?,
                    username: row.try_get("", "username").ok(),
                    kind: row.try_get("", "kind").map_err(|e| e.to_string())?,
                    delta_nano_usd: delta_raw
                        .parse::<i128>()
                        .map_err(|_| "invalid stored delta_nano_usd".to_string())?,
                    balance_after_nano_usd: balance_after_raw
                        .map(|raw| raw.parse::<i128>())
                        .transpose()
                        .map_err(|_| "invalid stored balance_after_nano_usd".to_string())?,
                    meta_json: serde_json::from_str(&meta_raw)
                        .unwrap_or_else(|_| Value::Object(Default::default())),
                    created_at: row.try_get("", "created_at").map_err(|e| e.to_string())?,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok((entries, total))
    }
}

/// RC-L4 ledger meta. `refund` carries `(actor_user_id, manual)` for
/// `recharge_refund` rows.
fn ledger_meta(
    order: &RechargeOrder,
    provider_order_id: Option<&str>,
    refund: Option<(&str, bool)>,
) -> Value {
    let mut meta = serde_json::json!({
        "order_id": order.id,
        "payment_channel_id": order.payment_channel_id,
        "channel_type_id": order.channel_type_id,
        "pay_currency": order.pay_currency,
        "pay_amount": order.pay_amount,
        "usd_rate": order.usd_rate,
        "provider_order_id": provider_order_id.or(order.provider_order_id.as_deref()),
    });
    if let Some((actor_user_id, manual)) = refund
        && let Some(object) = meta.as_object_mut()
    {
        object.insert("actor_user_id".to_string(), actor_user_id.into());
        object.insert("manual".to_string(), manual.into());
    }
    meta
}

fn map_channel_write(result: Result<(), sea_orm::DbErr>) -> Result<(), ChannelWriteError> {
    result.map_err(|error| {
        let message = error.to_string();
        // The unique expression index rejects duplicate lower(trim(name))
        // values that race past the handler pre-check (RC-A6).
        if message.contains("uidx_payment_channels_name")
            || message.to_uppercase().contains("UNIQUE")
        {
            ChannelWriteError::NameExists
        } else {
            ChannelWriteError::Internal(message)
        }
    })
}
