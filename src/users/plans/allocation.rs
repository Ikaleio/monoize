use super::*;

#[derive(Default)]
pub(in crate::users) struct PlanUsageBatch {
    prefix: u128,
    rows: Vec<(String, String, String, i128)>,
}

impl PlanUsageBatch {
    fn id(&self, offset: usize) -> String {
        uuid::Uuid::from_u128(self.prefix | offset as u128).to_string()
    }
}

impl PlanChargeAllocation {
    pub(crate) fn apply_to_breakdown(&self, breakdown: &mut serde_json::Value) {
        let Some(object) = breakdown.as_object_mut() else {
            return;
        };
        let pre_plan = object.get("final_charge_nano").cloned().unwrap_or_default();
        object.entry("pre_plan_charge_nano").or_insert(pre_plan);
        object.insert(
            "final_charge_nano".to_string(),
            self.adjusted_charge_nano_usd.to_string().into(),
        );
        object.insert(
            "plan".to_string(),
            serde_json::json!({
                "subscription_id": self.subscription_id,
                "plan_id": self.plan_id,
                "multiplier": self.multiplier,
                "covered_nano": self.plan_covered_nano_usd.to_string(),
                "fallback_nano": self.fallback_nano_usd.to_string(),
            }),
        );
    }
}

impl UserStore {
    pub(in crate::users) async fn plan_capacity_on(
        &self,
        conn: &impl ConnectionTrait,
        subscription: &SubscriptionSnapshot,
        now: Timestamp,
    ) -> Result<PlanCapacity, String> {
        let usage = self.usage_snapshot_on(conn, subscription, now).await?;
        Ok(PlanCapacity {
            subscription_id: subscription.id.clone(),
            remaining: Self::remaining_capacity(subscription, usage.sums)?,
            valid_until: usage
                .next_reset_at
                .into_iter()
                .flatten()
                .min()
                .unwrap_or(Timestamp::MAX),
        })
    }

    pub async fn has_plan_capacity_for_groups(
        &self,
        user_id: &str,
        api_key_id: Option<&str>,
        billing_group_ids: &[String],
        pending_nano_usd: i128,
    ) -> Result<bool, String> {
        self.wait_for_prior_charges(user_id)
            .await
            .map_err(|e| e.message)?;
        if api_key_id.is_none() || billing_group_ids.is_empty() {
            return Ok(false);
        }
        let Some(subscription) = self.plan_access_for_user(user_id).await? else {
            return Ok(false);
        };
        if !billing_group_ids
            .iter()
            .any(|group| subscription.group_ids.contains(group))
        {
            return Ok(false);
        }
        let capacity = self
            .plan_capacity
            .get_or_load(
                user_id,
                |entry| {
                    entry.subscription_id == subscription.id && Timestamp::now() < entry.valid_until
                },
                || async {
                    self.plan_capacity_on(self.db.read(), &subscription, Timestamp::now())
                        .await
                        .map(Some)
                },
            )
            .await?
            .expect("an active plan has capacity data");
        let pending = subscription
            .multiplier
            .checked_scale_i128(pending_nano_usd.max(0))
            .ok_or_else(|| "pending plan charge overflow".to_string())?;
        let now = Timestamp::now();
        // `capacity.valid_until` is the earliest rolling-window reset instant;
        // once it passes, remaining quota can only increase, so keep it as the
        // cache reload bound above without turning it into a denial here.
        Ok(subscription.expires_at > now
            && capacity.subscription_id == subscription.id
            && capacity.remaining > pending)
    }

    pub(crate) async fn allocate_plan_charge_tx(
        &self,
        tx: &DatabaseTransaction,
        request: PlanChargeRequest<'_>,
    ) -> Result<PlanChargeAllocation, BillingError> {
        let subscription = self
            .active_subscription_on(tx, request.user_id, request.now, true)
            .await
            .map_err(|error| BillingError::new(BillingErrorKind::Internal, error))?;
        let mut capacity = match &subscription {
            Some(plan) => Some(
                self.plan_capacity_on(tx, plan, request.now)
                    .await
                    .map_err(|error| BillingError::new(BillingErrorKind::Internal, error))?,
            ),
            None => None,
        };
        let mut usage = PlanUsageBatch::default();
        let now = request.now;
        let allocation = Self::allocate_charge(
            request,
            subscription.as_ref(),
            capacity.as_mut(),
            &mut usage,
        )?;
        if let Some(plan) = subscription {
            self.insert_plan_usage(tx, &plan, now, usage).await?;
        }
        Ok(allocation)
    }

    pub(in crate::users) fn allocate_charge(
        request: PlanChargeRequest<'_>,
        subscription: Option<&SubscriptionSnapshot>,
        capacity: Option<&mut PlanCapacity>,
        usage: &mut PlanUsageBatch,
    ) -> Result<PlanChargeAllocation, BillingError> {
        let PlanChargeRequest {
            api_key_id,
            billing_group_id,
            request_id,
            settled_charge_nano_usd,
            ..
        } = request;
        let eligible = api_key_id
            .zip(billing_group_id)
            .zip(subscription.zip(capacity))
            .filter(|((_, group), (sub, _))| {
                settled_charge_nano_usd > 0 && sub.group_ids.iter().any(|id| id == group)
            });
        let Some(((api_key_id, group_id), (subscription, capacity))) = eligible else {
            return Ok(PlanChargeAllocation {
                adjusted_charge_nano_usd: settled_charge_nano_usd.max(0),
                plan_covered_nano_usd: 0,
                fallback_nano_usd: settled_charge_nano_usd.max(0),
                subscription_id: None,
                plan_id: None,
                multiplier: None,
            });
        };
        let adjusted = subscription
            .multiplier
            .checked_scale_i128(settled_charge_nano_usd)
            .ok_or_else(|| {
                BillingError::new(BillingErrorKind::Overflow, "plan multiplier overflow")
            })?;
        let covered = adjusted.min(capacity.remaining);
        capacity.remaining -= covered;
        let fallback = adjusted.checked_sub(covered).ok_or_else(|| {
            BillingError::new(BillingErrorKind::Overflow, "plan allocation overflow")
        })?;
        if covered > 0 {
            if usage.rows.is_empty() {
                usage.prefix = uuid::Uuid::new_v4().as_u128() & !0xffff;
            }
            usage.rows.push((
                api_key_id.to_owned(),
                request_id.to_owned(),
                group_id.to_owned(),
                covered,
            ));
        }
        Ok(PlanChargeAllocation {
            adjusted_charge_nano_usd: adjusted,
            plan_covered_nano_usd: covered,
            fallback_nano_usd: fallback,
            subscription_id: Some(subscription.id.clone()),
            plan_id: Some(subscription.plan_id.clone()),
            multiplier: Some(subscription.multiplier.canonical()),
        })
    }

    /// The subscription is locked. Consecutive low bits give the whole group
    /// one insertion point, even on a clock tie. Read both sides once and
    /// shift the (normally empty) successor set only once per transaction.
    pub(in crate::users) async fn insert_plan_usage(
        &self,
        tx: &DatabaseTransaction,
        subscription: &SubscriptionSnapshot,
        now: Timestamp,
        usage: PlanUsageBatch,
    ) -> Result<(), BillingError> {
        use std::fmt::Write;
        if usage.rows.is_empty() {
            return Ok(());
        }
        let internal = |error: String| BillingError::new(BillingErrorKind::Internal, error);
        let overflow =
            || BillingError::new(BillingErrorKind::Overflow, "plan usage cumulative overflow");
        let at = crate::timestamps::rfc3339(now);
        let neighbors = tx
            .query_all_raw(self.db.stmt(
                "SELECT 0 AS later, id, cumulative_nano_usd FROM (
                SELECT id, cumulative_nano_usd FROM billing_plan_usage
                WHERE subscription_id = $1 AND (created_at, id) < ($2, $3)
                ORDER BY created_at DESC, id DESC LIMIT 1
             ) preceding_usage UNION ALL
             SELECT 1 AS later, id, cumulative_nano_usd FROM billing_plan_usage
             WHERE subscription_id = $1 AND (created_at, id) >= ($2, $3)",
                vec![
                    subscription.id.as_str().into(),
                    at.as_str().into(),
                    usage.id(0).into(),
                ],
            ))
            .await
            .map_err(|e| internal(e.to_string()))?;
        let mut cumulative_nano_usd = 0i128;
        let mut successors = Vec::new();
        for row in neighbors {
            let cumulative = parse_usage_cumulative(&row).map_err(internal)?;
            if row
                .try_get::<i32>("", "later")
                .map_err(|e| internal(sql_err(e)))?
                == 0
            {
                cumulative_nano_usd = cumulative;
            } else {
                let id: String = row.try_get("", "id").map_err(|e| internal(sql_err(e)))?;
                successors.push((id, cumulative));
            }
        }
        let initial = cumulative_nano_usd;
        let mut sql = String::from(
            "INSERT INTO billing_plan_usage (id, subscription_id, user_id, api_key_id, request_id, group_id, amount_nano_usd, cumulative_nano_usd, created_at) VALUES ",
        );
        let mut values = vec![
            SeaValue::from(subscription.id.as_str()),
            subscription.user_id.as_str().into(),
            at.into(),
        ];
        for (index, (api, request, group, covered)) in usage.rows.iter().enumerate() {
            cumulative_nano_usd = cumulative_nano_usd
                .checked_add(*covered)
                .ok_or_else(overflow)?;
            if index > 0 {
                sql.push(',');
            }
            let base = values.len();
            write!(
                sql,
                "(${},$1,$2,${},${},${},${},${},$3)",
                base + 1,
                base + 2,
                base + 3,
                base + 4,
                base + 5,
                base + 6
            )
            .unwrap();
            values.extend([
                SeaValue::from(usage.id(index)),
                api.as_str().into(),
                request.as_str().into(),
                group.as_str().into(),
                covered.to_string().into(),
                cumulative_nano_usd.to_string().into(),
            ]);
        }
        tx.execute_raw(self.db.stmt(&sql, values))
            .await
            .map_err(|e| internal(e.to_string()))?;
        let delta = cumulative_nano_usd
            .checked_sub(initial)
            .ok_or_else(overflow)?;
        for (id, previous) in successors {
            let shifted = previous.checked_add(delta).ok_or_else(overflow)?;
            tx.execute_raw(self.db.stmt(
                "UPDATE billing_plan_usage SET cumulative_nano_usd = $1 WHERE id = $2",
                vec![shifted.to_string().into(), id.into()],
            ))
            .await
            .map_err(|e| internal(e.to_string()))?;
        }
        Ok(())
    }
}
