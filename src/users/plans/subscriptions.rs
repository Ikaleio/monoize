use super::*;
use crate::users::store::codes::{CodeError, GrantedPlan};

impl UserStore {
    // A grant snapshots its terms. Only access is cacheable; consumption
    // and settlement must still read the current usage inside the transaction.
    pub(super) async fn plan_access_for_user(
        &self,
        user_id: &str,
    ) -> Result<Option<std::sync::Arc<SubscriptionSnapshot>>, String> {
        let access = self.plan_access.get_or_load(
            user_id,
            |entry| Timestamp::now() < entry.valid_until,
            || async {
                let now = Timestamp::now();
                let rows = self.db.read().query_all_raw(self.db.stmt(
                    &format!("SELECT {SUBSCRIPTION_COLUMNS} FROM billing_plan_subscriptions WHERE user_id = $1 AND expires_at > $2 AND revoked_at IS NULL ORDER BY expires_at DESC, id ASC"),
                    vec![user_id.into(), crate::timestamps::rfc3339(now).into()],
                )).await.map_err(|e| e.to_string())?;
                let mut valid_until = Timestamp::MAX;
                let mut subscription = None;
                for row in rows {
                    let starts_at = parse_time(&row, "starts_at")?;
                    if starts_at > now {
                        valid_until = valid_until.min(starts_at);
                        continue;
                    }
                    let active = row_to_subscription(&row)?;
                    if active.expires_at > now {
                        valid_until = valid_until.min(active.expires_at);
                        subscription = Some(std::sync::Arc::new(active));
                        break;
                    }
                }
                Ok(Some(PlanAccess { subscription, valid_until }))
            },
        ).await?;
        Ok(access.and_then(|entry| entry.subscription))
    }

    pub(in crate::users) async fn active_subscription_on<C: ConnectionTrait>(
        &self,
        connection: &C,
        user_id: &str,
        now: Timestamp,
        lock: bool,
    ) -> Result<Option<SubscriptionSnapshot>, String> {
        let lock_suffix = if lock && self.db.is_postgres() {
            " FOR UPDATE"
        } else {
            ""
        };
        let row = connection
            .query_one_raw(self.db.stmt(
                &format!("SELECT {SUBSCRIPTION_COLUMNS} FROM billing_plan_subscriptions WHERE user_id = $1 AND starts_at <= $2 AND expires_at > $2 AND revoked_at IS NULL ORDER BY expires_at DESC, id ASC LIMIT 1{lock_suffix}"),
                vec![user_id.into(), crate::timestamps::rfc3339(now).into()],
            ))
            .await
            .map_err(|error| error.to_string())?;
        row.as_ref().map(row_to_subscription).transpose()
    }

    pub(super) async fn usage_snapshot_on<C: ConnectionTrait>(
        &self,
        connection: &C,
        subscription: &SubscriptionSnapshot,
        now: Timestamp,
    ) -> Result<PlanUsageSnapshot, String> {
        // BP-U7: probe 0 reads the C(T) row; probe `index + 1` reads the first row of
        // window `index`. One statement keeps every probe on the same snapshot.
        let windows = subscription.limits.values();
        let mut sql = format!(
            "SELECT 0 AS probe, {USAGE_PROBE_COLUMNS} FROM (SELECT {USAGE_PROBE_COLUMNS} FROM billing_plan_usage WHERE subscription_id = $1 AND created_at <= $2 ORDER BY created_at DESC, id DESC LIMIT 1) AS probe_0"
        );
        let mut values: Vec<SeaValue> = vec![
            subscription.id.clone().into(),
            crate::timestamps::rfc3339(now).into(),
        ];
        for (index, (seconds, limit)) in windows.iter().enumerate() {
            if limit.is_none() {
                continue;
            }
            let start = now
                .checked_sub(SignedDuration::from_secs(*seconds))
                .map_err(|_| "plan window timestamp overflow".to_string())?;
            values.push(crate::timestamps::rfc3339(start).into());
            let probe = index + 1;
            let start_placeholder = values.len();
            sql.push_str(&format!(
                " UNION ALL SELECT {probe} AS probe, {USAGE_PROBE_COLUMNS} FROM (SELECT {USAGE_PROBE_COLUMNS} FROM billing_plan_usage WHERE subscription_id = $1 AND created_at > ${start_placeholder} AND created_at <= $2 ORDER BY created_at ASC, id ASC LIMIT 1) AS probe_{probe}"
            ));
        }
        let rows = connection
            .query_all_raw(self.db.stmt(&sql, values))
            .await
            .map_err(|error| error.to_string())?;
        let mut probes: [Option<UsageProbe>; 5] = Default::default();
        for row in &rows {
            let probe = row.try_get::<i32>("", "probe").map_err(sql_err)?;
            let slot = usize::try_from(probe)
                .ok()
                .and_then(|probe| probes.get_mut(probe))
                .ok_or_else(|| sql_err("unexpected plan usage probe"))?;
            *slot = Some(UsageProbe::from_row(row)?);
        }
        let [latest, window_probes @ ..] = probes;
        let mut usage = PlanUsageSnapshot::default();
        for (index, ((seconds, _), first)) in windows.into_iter().zip(window_probes).enumerate() {
            let Some(first) = first else {
                continue;
            };
            let latest = latest
                .as_ref()
                .ok_or_else(|| sql_err("plan usage window row without a latest row"))?;
            let used = latest
                .cumulative
                .checked_sub(first.preceding)
                .filter(|used| *used >= first.amount)
                .ok_or_else(|| sql_err("plan usage cumulative sums are inconsistent"))?;
            usage.sums[index] = used;
            usage.next_reset_at[index] = Some(
                first
                    .created_at
                    .checked_add(SignedDuration::from_secs(seconds))
                    .map_err(|_| "plan window timestamp overflow".to_string())?,
            );
        }
        Ok(usage)
    }

    pub(super) fn remaining_capacity(
        subscription: &SubscriptionSnapshot,
        sums: [i128; 4],
    ) -> Result<i128, String> {
        subscription
            .limits
            .values()
            .into_iter()
            .enumerate()
            .filter_map(|(index, (_, limit))| limit.map(|limit| (index, limit)))
            .map(|(index, limit)| {
                limit
                    .checked_sub(sums[index])
                    .map(|value| value.max(0))
                    .ok_or_else(|| "plan remaining capacity overflow".to_string())
            })
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .min()
            .ok_or_else(|| "subscription has no configured limit".to_string())
    }

    pub(super) fn window_usage(
        limit: Option<i128>,
        used: i128,
        next_reset_at: Option<Timestamp>,
    ) -> Result<Option<PlanWindowUsage>, String> {
        limit
            .map(|limit| {
                let remaining = limit
                    .checked_sub(used)
                    .ok_or_else(|| "plan remaining capacity overflow".to_string())?
                    .max(0);
                Ok(PlanWindowUsage {
                    limit_nano_usd: limit.to_string(),
                    used_nano_usd: used.to_string(),
                    remaining_nano_usd: remaining.to_string(),
                    next_reset_at,
                })
            })
            .transpose()
    }

    pub(super) async fn subscription_response_on<C: ConnectionTrait>(
        &self,
        connection: &C,
        subscription: SubscriptionSnapshot,
        now: Timestamp,
    ) -> Result<BillingPlanSubscription, String> {
        let usage = self
            .usage_snapshot_on(connection, &subscription, now)
            .await?;
        Ok(BillingPlanSubscription {
            id: subscription.id,
            user_id: subscription.user_id,
            plan_id: subscription.plan_id,
            price_id: subscription.price_id,
            plan_name: subscription.plan_name,
            plan_description: subscription.plan_description,
            group_ids: subscription.group_ids,
            model_limits: subscription.model_limits,
            price_nano_usd: subscription.price_nano_usd.map(|price| price.to_string()),
            starts_at: subscription.starts_at,
            expires_at: subscription.expires_at,
            windows: BillingPlanUsageWindows {
                five_hour: Self::window_usage(
                    subscription.limits.five_hour,
                    usage.sums[0],
                    usage.next_reset_at[0],
                )?,
                twenty_four_hour: Self::window_usage(
                    subscription.limits.twenty_four_hour,
                    usage.sums[1],
                    usage.next_reset_at[1],
                )?,
                seven_day: Self::window_usage(
                    subscription.limits.seven_day,
                    usage.sums[2],
                    usage.next_reset_at[2],
                )?,
                thirty_day: Self::window_usage(
                    subscription.limits.thirty_day,
                    usage.sums[3],
                    usage.next_reset_at[3],
                )?,
            },
        })
    }

    /// Return `(group_ids, model_limits)` for the user's active subscription without loading usage.
    pub(crate) async fn get_active_billing_plan_access(
        &self,
        user_id: &str,
    ) -> Result<Option<(Vec<String>, Vec<String>)>, String> {
        let Some(subscription) = self.plan_access_for_user(user_id).await? else {
            return Ok(None);
        };
        if subscription.group_ids.is_empty() {
            return Err(sql_err("active subscription has no routing groups"));
        }
        Ok(Some((
            subscription.group_ids.clone(),
            subscription.model_limits.clone(),
        )))
    }

    /// Return the user's active subscription groups without loading usage.
    pub(crate) async fn get_active_billing_plan_group_ids(
        &self,
        user_id: &str,
    ) -> Result<Option<Vec<String>>, String> {
        Ok(self
            .get_active_billing_plan_access(user_id)
            .await?
            .map(|(groups, _)| groups))
    }

    /// Active subscription `(plan_name, expires_at, group_ids)` per user for the admin users list.
    pub async fn list_active_plan_summaries(
        &self,
        users: &[crate::users::User],
    ) -> Result<std::collections::HashMap<String, (String, Timestamp, Vec<String>)>, String> {
        let now = Timestamp::now();
        let mut values = vec![crate::timestamps::rfc3339(now).into()];
        let filter = crate::users::store::user_page_filter(users, &mut values);
        let rows = self
            .db
            .read()
            .query_all_raw(self.db.stmt(
                &format!("SELECT user_id, plan_name, expires_at, group_ids FROM billing_plan_subscriptions WHERE starts_at <= $1 AND expires_at > $1 AND revoked_at IS NULL{filter} ORDER BY user_id ASC, expires_at DESC, id ASC"),
                values,
            ))
            .await
            .map_err(|error| error.to_string())?;
        let mut summaries = std::collections::HashMap::new();
        for row in rows {
            let user_id: String = row.try_get("", "user_id").map_err(sql_err)?;
            if summaries.contains_key(&user_id) {
                continue;
            }
            let plan_name: String = row.try_get("", "plan_name").map_err(sql_err)?;
            let group_ids_raw: String = row.try_get("", "group_ids").map_err(sql_err)?;
            let group_ids =
                parse_group_ids_json(Some(&group_ids_raw), "billing_plan_subscriptions.group_ids")?;
            summaries.insert(
                user_id,
                (plan_name, parse_time(&row, "expires_at")?, group_ids),
            );
        }
        Ok(summaries)
    }

    pub async fn get_active_billing_plan_subscription(
        &self,
        user_id: &str,
    ) -> Result<Option<BillingPlanSubscription>, String> {
        let now = Timestamp::now();
        let read = self.db.read();
        let Some(subscription) = self
            .active_subscription_on(read, user_id, now, false)
            .await?
        else {
            return Ok(None);
        };
        self.subscription_response_on(read, subscription, now)
            .await
            .map(Some)
    }
}

struct SubscriptionInsert<'a> {
    user_id: &'a str,
    plan_id: &'a str,
    price_id: Option<&'a str>,
    plan_row: &'a sea_orm::QueryResult,
    price_nano_usd: Option<i128>,
    now_raw: &'a str,
    expires_raw: &'a str,
}

struct PlanPurchaseRecord<'a> {
    user_id: &'a str,
    plan_id: &'a str,
    price_id: &'a str,
    plan_row: &'a sea_orm::QueryResult,
    price: i128,
    duration_seconds: i64,
    unlimited: bool,
    new_balance: i128,
    now_raw: &'a str,
    expires_at: Timestamp,
}

impl UserStore {
    async fn debit_plan_purchase_balance_tx(
        &self,
        tx: &sea_orm::DatabaseTransaction,
        user_id: &str,
        user_row: &sea_orm::QueryResult,
        price: i128,
        now_raw: &str,
    ) -> Result<Result<(bool, i128), String>, String> {
        let unlimited = crate::users::store::decode_required_bool(user_row, "balance_unlimited")?;
        let old_balance = parse_nano_usd(
            &user_row
                .try_get::<String>("", "balance_nano_usd")
                .map_err(sql_err)?,
        )
        .map_err(sql_err)?;
        if unlimited {
            return Ok(Ok((true, old_balance)));
        }
        let value = old_balance
            .checked_sub(price)
            .ok_or_else(|| "prepaid balance subtraction overflow".to_string())?;
        if value < 0 {
            return Ok(Err("insufficient_balance".to_string()));
        }
        tx.execute_raw(self.db.stmt(
            "UPDATE users SET balance_nano_usd = $1, updated_at = $2 WHERE id = $3",
            vec![value.to_string().into(), now_raw.into(), user_id.into()],
        ))
        .await
        .map_err(|error| error.to_string())?;
        Ok(Ok((false, value)))
    }

    async fn lock_user_exists_tx(
        &self,
        tx: &sea_orm::DatabaseTransaction,
        user_id: &str,
    ) -> Result<bool, String> {
        let user_lock = if self.db.is_postgres() {
            " FOR UPDATE"
        } else {
            ""
        };
        let found = tx
            .query_one_raw(self.db.stmt(
                &format!("SELECT id FROM users WHERE id = $1{user_lock}"),
                vec![user_id.into()],
            ))
            .await
            .map_err(|error| error.to_string())?
            .is_some();
        Ok(found)
    }

    async fn revoke_active_subscription_tx(
        &self,
        tx: &sea_orm::DatabaseTransaction,
        user_id: &str,
        now: Timestamp,
        now_raw: &str,
    ) -> Result<(), String> {
        if let Some(active) = self.active_subscription_on(tx, user_id, now, true).await? {
            tx.execute_raw(self.db.stmt(
                "UPDATE billing_plan_subscriptions SET revoked_at = $1 WHERE id = $2 AND revoked_at IS NULL",
                vec![now_raw.into(), active.id.into()],
            ))
            .await
            .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    async fn insert_subscription_from_plan_tx(
        &self,
        tx: &sea_orm::DatabaseTransaction,
        row: SubscriptionInsert<'_>,
    ) -> Result<(String, String), String> {
        let subscription_id = uuid::Uuid::new_v4().to_string();
        let plan_name: String = row.plan_row.try_get("", "name").map_err(sql_err)?;
        let plan_description: String = row.plan_row.try_get("", "description").map_err(sql_err)?;
        let groups_json: String = row.plan_row.try_get("", "group_ids").map_err(sql_err)?;
        let model_limits_json: String =
            row.plan_row.try_get("", "model_limits").map_err(sql_err)?;
        tx.execute_raw(self.db.stmt(
            "INSERT INTO billing_plan_subscriptions (id, user_id, plan_id, price_id, plan_name, plan_description, limit_5h_nano_usd, limit_24h_nano_usd, limit_7d_nano_usd, limit_30d_nano_usd, group_ids, model_limits, price_nano_usd, starts_at, expires_at, created_at, revoked_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $14, NULL)",
            vec![
                subscription_id.clone().into(),
                row.user_id.into(),
                row.plan_id.into(),
                row.price_id.map(str::to_owned).into(),
                plan_name.clone().into(),
                plan_description.into(),
                row.plan_row.try_get::<Option<String>>("", "limit_5h_nano_usd").map_err(sql_err)?.into(),
                row.plan_row.try_get::<Option<String>>("", "limit_24h_nano_usd").map_err(sql_err)?.into(),
                row.plan_row.try_get::<Option<String>>("", "limit_7d_nano_usd").map_err(sql_err)?.into(),
                row.plan_row.try_get::<Option<String>>("", "limit_30d_nano_usd").map_err(sql_err)?.into(),
                groups_json.into(),
                model_limits_json.into(),
                row.price_nano_usd.map(|p| p.to_string()).into(),
                row.now_raw.into(),
                row.expires_raw.into(),
            ],
        ))
        .await
        .map_err(|error| error.to_string())?;
        Ok((subscription_id, plan_name))
    }

    pub(in crate::users) async fn grant_code_plan_tx(
        &self,
        tx: &DatabaseTransaction,
        user_id: &str,
        plan_id: &str,
        duration: i64,
        now: Timestamp,
    ) -> Result<GrantedPlan, CodeError> {
        if self
            .active_subscription_on(tx, user_id, now, true)
            .await?
            .is_some()
        {
            return Err(CodeError::ActiveSubscription);
        }
        // Codes are admin grants. Listing controls marketplace purchases only.
        let lock = if self.db.is_postgres() {
            " FOR SHARE"
        } else {
            ""
        };
        let plan_row = tx
            .query_one_raw(self.db.stmt(
                &format!("SELECT {PLAN_COLUMNS} FROM billing_plans WHERE id = $1{lock}"),
                vec![plan_id.into()],
            ))
            .await?
            .ok_or(CodeError::PlanUnavailable)?;
        let groups: String = plan_row.try_get("", "group_ids")?;
        let expires = now
            .checked_add(SignedDuration::from_secs(duration))
            .map_err(|_| "plan expiry overflow".to_string())?;
        let expires_at = crate::timestamps::rfc3339(expires);
        let (_, name) = self
            .insert_subscription_from_plan_tx(
                tx,
                SubscriptionInsert {
                    user_id,
                    plan_id,
                    price_id: None,
                    plan_row: &plan_row,
                    price_nano_usd: None,
                    now_raw: &crate::timestamps::rfc3339(now),
                    expires_raw: &expires_at,
                },
            )
            .await?;
        Ok(GrantedPlan {
            name,
            expires_at,
            group_ids: parse_group_ids_json(Some(&groups), "billing_plans.group_ids")?,
        })
    }

    async fn record_plan_purchase_tx(
        &self,
        tx: &sea_orm::DatabaseTransaction,
        purchase: PlanPurchaseRecord<'_>,
    ) -> Result<(), String> {
        let expires_raw = crate::timestamps::rfc3339(purchase.expires_at);
        let (subscription_id, plan_name) = self
            .insert_subscription_from_plan_tx(
                tx,
                SubscriptionInsert {
                    user_id: purchase.user_id,
                    plan_id: purchase.plan_id,
                    price_id: Some(purchase.price_id),
                    plan_row: purchase.plan_row,
                    price_nano_usd: Some(purchase.price),
                    now_raw: purchase.now_raw,
                    expires_raw: &expires_raw,
                },
            )
            .await?;
        self.insert_billing_ledger_tx(
            tx,
            BillingLedgerEntry {
                user_id: purchase.user_id,
                kind: "plan_purchase",
                delta_nano_usd: if purchase.unlimited {
                    0
                } else {
                    -purchase.price
                },
                balance_after_nano_usd: Some(purchase.new_balance),
                meta: &serde_json::json!({
                    "plan_id": purchase.plan_id,
                    "plan_name": plan_name,
                    "price_id": purchase.price_id,
                    "subscription_id": subscription_id,
                    "duration_seconds": purchase.duration_seconds,
                    "expires_at": expires_raw,
                }),
                created_at_rfc3339: purchase.now_raw,
            },
        )
        .await
        .map_err(|error| error.message)
    }

    pub async fn purchase_billing_plan(
        &self,
        user_id: &str,
        plan_id: &str,
        price_id: &str,
    ) -> Result<Result<BillingPlanSubscription, String>, String> {
        self.wait_for_balance_writes(user_id)
            .await
            .map_err(|error| error.message)?;
        let write = self.db.write().await;
        let tx = write.begin().await.map_err(|error| error.to_string())?;
        let user_lock = if self.db.is_postgres() {
            " FOR UPDATE"
        } else {
            ""
        };
        let user_row = tx
            .query_one_raw(self.db.stmt(
                &format!("SELECT balance_nano_usd, balance_unlimited, enabled FROM users WHERE id = $1{user_lock}"),
                vec![user_id.into()],
            ))
            .await
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "not_found".to_string())?;
        if !crate::users::store::decode_required_bool(&user_row, "enabled")? {
            return Ok(Err("user_disabled".to_string()));
        }
        // Sample time after the owner lock. A concurrent purchase may have
        // committed a subscription starting after we began waiting for it.
        let now = Timestamp::now();
        let now_raw = crate::timestamps::rfc3339(now);
        if self
            .active_subscription_on(&tx, user_id, now, true)
            .await?
            .is_some()
        {
            return Ok(Err("active_subscription_exists".to_string()));
        }
        let plan_lock = if self.db.is_postgres() {
            " FOR SHARE"
        } else {
            ""
        };
        let Some(plan_row) = tx
            .query_one_raw(self.db.stmt(
                &format!("SELECT {PLAN_COLUMNS} FROM billing_plans WHERE id = $1 AND listed = 1{plan_lock}"),
                vec![plan_id.into()],
            ))
            .await
            .map_err(|error| error.to_string())?
        else {
            return Ok(Err("plan_not_available".to_string()));
        };
        let Some(price_row) = tx
            .query_one_raw(self.db.stmt(
                "SELECT id, price_nano_usd, duration_seconds FROM billing_plan_prices WHERE id = $1 AND plan_id = $2",
                vec![price_id.into(), plan_id.into()],
            ))
            .await
            .map_err(|error| error.to_string())?
        else {
            return Ok(Err("plan_not_available".to_string()));
        };
        let price = parse_nano_usd(
            &price_row
                .try_get::<String>("", "price_nano_usd")
                .map_err(sql_err)?,
        )
        .map_err(sql_err)?;
        let duration_seconds: i64 = price_row.try_get("", "duration_seconds").map_err(sql_err)?;
        if price <= 0 || duration_seconds <= 0 {
            return Err("invalid stored subscription price or duration".to_string());
        }
        let expires_at = now
            .checked_add(SignedDuration::from_secs(duration_seconds))
            .map_err(|_| "plan expiry overflow".to_string())?;
        let (unlimited, new_balance) = match self
            .debit_plan_purchase_balance_tx(&tx, user_id, &user_row, price, &now_raw)
            .await?
        {
            Ok(outcome) => outcome,
            Err(reason) => return Ok(Err(reason)),
        };
        self.record_plan_purchase_tx(
            &tx,
            PlanPurchaseRecord {
                user_id,
                plan_id,
                price_id,
                plan_row: &plan_row,
                price,
                duration_seconds,
                unlimited,
                new_balance,
                now_raw: &now_raw,
                expires_at,
            },
        )
        .await?;
        tx.commit().await.map_err(|error| error.to_string())?;
        self.plan_access.invalidate(user_id);
        self.plan_capacity.invalidate(user_id);
        self.balance_cache.invalidate(user_id);
        self.get_active_billing_plan_subscription(user_id)
            .await?
            .ok_or_else(|| "created subscription is not active".to_string())
            .map(Ok)
    }

    pub async fn assign_billing_plan_subscription(
        &self,
        user_id: &str,
        plan_id: &str,
        duration_seconds: i64,
    ) -> Result<Result<BillingPlanSubscription, String>, String> {
        if duration_seconds <= 0 {
            return Ok(Err("invalid_plan_duration".to_string()));
        }
        let write = self.db.write().await;
        let tx = write.begin().await.map_err(|error| error.to_string())?;
        if !self.lock_user_exists_tx(&tx, user_id).await? {
            return Ok(Err("not_found".to_string()));
        }
        let now = Timestamp::now();
        let Ok(expires_at) = now.checked_add(SignedDuration::from_secs(duration_seconds)) else {
            return Ok(Err("invalid_plan_duration".to_string()));
        };
        let now_raw = crate::timestamps::rfc3339(now);
        let plan_lock = if self.db.is_postgres() {
            " FOR SHARE"
        } else {
            ""
        };
        let Some(plan_row) = tx
            .query_one_raw(self.db.stmt(
                &format!("SELECT {PLAN_COLUMNS} FROM billing_plans WHERE id = $1{plan_lock}"),
                vec![plan_id.into()],
            ))
            .await
            .map_err(|error| error.to_string())?
        else {
            return Ok(Err("plan_not_available".to_string()));
        };
        self.revoke_active_subscription_tx(&tx, user_id, now, &now_raw)
            .await?;
        let expires_raw = crate::timestamps::rfc3339(expires_at);
        self.insert_subscription_from_plan_tx(
            &tx,
            SubscriptionInsert {
                user_id,
                plan_id,
                price_id: None,
                plan_row: &plan_row,
                price_nano_usd: None,
                now_raw: &now_raw,
                expires_raw: &expires_raw,
            },
        )
        .await?;
        tx.commit().await.map_err(|error| error.to_string())?;
        self.plan_access.invalidate(user_id);
        self.plan_capacity.invalidate(user_id);
        self.get_active_billing_plan_subscription(user_id)
            .await?
            .ok_or_else(|| "created subscription is not active".to_string())
            .map(Ok)
    }

    pub async fn revoke_billing_plan_subscription(
        &self,
        user_id: &str,
    ) -> Result<Result<(), String>, String> {
        let write = self.db.write().await;
        let tx = write.begin().await.map_err(|error| error.to_string())?;
        if !self.lock_user_exists_tx(&tx, user_id).await? {
            return Ok(Err("not_found".to_string()));
        }
        let now = Timestamp::now();
        let now_raw = crate::timestamps::rfc3339(now);
        self.revoke_active_subscription_tx(&tx, user_id, now, &now_raw)
            .await?;
        tx.commit().await.map_err(|error| error.to_string())?;
        self.plan_access.invalidate(user_id);
        self.plan_capacity.invalidate(user_id);
        Ok(Ok(()))
    }
}
