use super::*;

fn decode_price(row: &QueryResult) -> Result<BillingPlanPrice, String> {
    let price_nano_usd: String = row.try_get("", "price_nano_usd").map_err(sql_err)?;
    let parsed = parse_nano_usd(&price_nano_usd).map_err(sql_err)?;
    if parsed <= 0 || parsed.to_string() != price_nano_usd {
        return Err(sql_err("invalid stored plan price"));
    }
    let duration_seconds: i64 = row.try_get("", "duration_seconds").map_err(sql_err)?;
    if duration_seconds <= 0 {
        return Err(sql_err("invalid stored plan duration"));
    }
    Ok(BillingPlanPrice {
        id: row.try_get("", "id").map_err(sql_err)?,
        price_nano_usd,
        duration_seconds,
        created_at: parse_time(row, "created_at")?,
    })
}

fn plan_common_values(plan: &ValidatedPlan, now: &str) -> Result<Vec<SeaValue>, String> {
    let groups_json = serialize_group_ids_json(&plan.group_ids)?;
    let model_limits_json = serde_json::to_string(&plan.model_limits).map_err(|e| e.to_string())?;
    Ok(vec![
        plan.name.clone().into(),
        plan.description.clone().into(),
        plan.limits.five_hour.map(|value| value.to_string()).into(),
        plan.limits
            .twenty_four_hour
            .map(|value| value.to_string())
            .into(),
        plan.limits.seven_day.map(|value| value.to_string()).into(),
        plan.limits.thirty_day.map(|value| value.to_string()).into(),
        groups_json.into(),
        model_limits_json.into(),
        SeaValue::Int(Some(if plan.listed { 1 } else { 0 })),
        now.to_string().into(),
    ])
}

impl BillingPlanPatch {
    fn merge(self, current: BillingPlan) -> BillingPlanInput {
        BillingPlanInput {
            name: self.name.unwrap_or(current.name),
            description: self.description.unwrap_or(current.description),
            limit_5h_nano_usd: self.limit_5h_nano_usd.unwrap_or(current.limit_5h_nano_usd),
            limit_24h_nano_usd: self
                .limit_24h_nano_usd
                .unwrap_or(current.limit_24h_nano_usd),
            limit_7d_nano_usd: self.limit_7d_nano_usd.unwrap_or(current.limit_7d_nano_usd),
            limit_30d_nano_usd: self
                .limit_30d_nano_usd
                .unwrap_or(current.limit_30d_nano_usd),
            group_ids: self.group_ids.unwrap_or(current.group_ids),
            model_limits: self.model_limits.unwrap_or(current.model_limits),
            listed: self.listed.unwrap_or(current.listed),
            prices: self.prices.unwrap_or_else(|| {
                current
                    .prices
                    .into_iter()
                    .map(|price| BillingPlanPriceInput {
                        price_nano_usd: Some(price.price_nano_usd),
                        price_usd: None,
                        duration_seconds: price.duration_seconds,
                    })
                    .collect()
            }),
        }
    }
}

impl UserStore {
    async fn validate_plan_groups(
        &self,
        tx: &DatabaseTransaction,
        group_ids: &[String],
    ) -> Result<Result<(), String>, String> {
        let ids = (1..=group_ids.len())
            .map(|i| format!("${i}"))
            .collect::<Vec<_>>()
            .join(",");
        let lock = if self.db.is_postgres() {
            " FOR KEY SHARE"
        } else {
            ""
        };
        let rows = tx
            .query_all_raw(self.db.stmt(
                &format!("SELECT id FROM monoize_groups WHERE id IN ({ids}) ORDER BY id{lock}"),
                group_ids.iter().map(|id| id.as_str().into()).collect(),
            ))
            .await
            .map_err(|e| e.to_string())?;
        if rows.len() != group_ids.len() {
            return Ok(Err("invalid_plan_groups".to_string()));
        }
        Ok(Ok(()))
    }

    pub(super) async fn load_plan_prices_on<C: ConnectionTrait>(
        &self,
        connection: &C,
        plan_id: &str,
    ) -> Result<Vec<BillingPlanPrice>, String> {
        let rows = connection
            .query_all_raw(self.db.stmt(
                "SELECT id, price_nano_usd, duration_seconds, created_at FROM billing_plan_prices WHERE plan_id = $1 ORDER BY duration_seconds ASC, id ASC",
                vec![plan_id.into()],
            ))
            .await
            .map_err(|error| error.to_string())?;
        rows.iter().map(decode_price).collect()
    }

    pub(super) async fn list_billing_plans_filtered(
        &self,
        listed_only: bool,
    ) -> Result<Vec<BillingPlan>, String> {
        let where_clause = if listed_only { " WHERE listed = 1" } else { "" };
        let read = self.db.read_snapshot().await?;
        let rows = read.query_all_raw(self.db.stmt(
            &format!("SELECT {PLAN_COLUMNS} FROM billing_plans{where_clause} ORDER BY created_at ASC, id ASC"),
            vec![],
        )).await.map_err(sql_err)?;
        let prices = read.query_all_raw(self.db.stmt(
            &format!("SELECT p.id, p.plan_id, p.price_nano_usd, p.duration_seconds, p.created_at FROM billing_plan_prices p JOIN billing_plans b ON b.id = p.plan_id{where_clause} ORDER BY p.plan_id, p.duration_seconds, p.id"),
            vec![],
        )).await.map_err(sql_err)?;
        read.commit().await.map_err(sql_err)?;
        let mut by_plan: std::collections::HashMap<String, Vec<BillingPlanPrice>> =
            Default::default();
        for row in prices {
            let id: String = row.try_get("", "plan_id").map_err(sql_err)?;
            by_plan.entry(id).or_default().push(decode_price(&row)?);
        }
        rows.into_iter()
            .map(|row| {
                let id: String = row.try_get("", "id").map_err(sql_err)?;
                row_to_plan(&row, by_plan.remove(&id).unwrap_or_default())
            })
            .collect()
    }
    pub async fn list_billing_plans(&self) -> Result<Vec<BillingPlan>, String> {
        self.list_billing_plans_filtered(false).await
    }

    pub async fn list_marketplace_billing_plans(&self) -> Result<Vec<BillingPlan>, String> {
        self.list_billing_plans_filtered(true).await
    }

    pub async fn get_billing_plan_by_id(&self, id: &str) -> Result<Option<BillingPlan>, String> {
        let read = self.db.read_snapshot().await?;
        let row = read
            .query_one_raw(self.db.stmt(
                &format!("SELECT {PLAN_COLUMNS} FROM billing_plans WHERE id = $1"),
                vec![id.into()],
            ))
            .await
            .map_err(|error| error.to_string())?;
        let Some(row) = row else {
            read.commit().await.map_err(sql_err)?;
            return Ok(None);
        };
        let prices = self.load_plan_prices_on(&read, id).await?;
        read.commit().await.map_err(sql_err)?;
        Ok(Some(row_to_plan(&row, prices)?))
    }

    pub(super) async fn plan_name_exists_on<C: ConnectionTrait>(
        &self,
        connection: &C,
        exclude_id: Option<&str>,
        name: &str,
    ) -> Result<bool, String> {
        let (sql, values) = match exclude_id {
            Some(exclude_id) => (
                "SELECT 1 AS one FROM billing_plans WHERE lower(trim(name)) = lower(trim($1)) AND id != $2 LIMIT 1",
                vec![name.into(), exclude_id.into()],
            ),
            None => (
                "SELECT 1 AS one FROM billing_plans WHERE lower(trim(name)) = lower(trim($1)) LIMIT 1",
                vec![name.into()],
            ),
        };
        Ok(connection
            .query_one_raw(self.db.stmt(sql, values))
            .await
            .map_err(|error| error.to_string())?
            .is_some())
    }

    pub(super) async fn insert_prices_tx(
        &self,
        tx: &DatabaseTransaction,
        plan_id: &str,
        prices: &[(i128, i64)],
        now: &str,
    ) -> Result<(), String> {
        for (amount, duration_seconds) in prices {
            tx.execute_raw(self.db.stmt(
                "INSERT INTO billing_plan_prices (id, plan_id, price_nano_usd, duration_seconds, created_at) VALUES ($1, $2, $3, $4, $5)",
                vec![
                    uuid::Uuid::new_v4().to_string().into(),
                    plan_id.into(),
                    amount.to_string().into(),
                    (*duration_seconds).into(),
                    now.into(),
                ],
            ))
            .await
            .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    pub async fn create_billing_plan(
        &self,
        input: BillingPlanInput,
    ) -> Result<Result<BillingPlan, String>, String> {
        let plan = match validate_plan_input(&input) {
            Ok(plan) => plan,
            Err(code) => return Ok(Err(code)),
        };
        let id = uuid::Uuid::new_v4().to_string();
        let now = crate::timestamps::rfc3339(Timestamp::now());
        let mut values = Vec::with_capacity(11);
        values.push(id.clone().into());
        values.extend(plan_common_values(&plan, &now)?);
        let write = self.db.write().await;
        let tx = write.begin().await.map_err(|error| error.to_string())?;
        if let Err(code) = self.validate_plan_groups(&tx, &plan.group_ids).await? {
            return Ok(Err(code));
        }
        if self.plan_name_exists_on(&tx, None, &plan.name).await? {
            return Ok(Err("plan_name_exists".to_string()));
        }
        let insert = tx
            .execute_raw(self.db.stmt(
                "INSERT INTO billing_plans (id, name, description, limit_5h_nano_usd, limit_24h_nano_usd, limit_7d_nano_usd, limit_30d_nano_usd, group_ids, model_limits, listed, created_at, updated_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $11)",
                values,
            ))
            .await;
        if let Err(error) = insert {
            let message = error.to_string();
            if is_plan_name_unique_violation(&message) {
                return Ok(Err("plan_name_exists".to_string()));
            }
            return Err(message);
        }
        self.insert_prices_tx(&tx, &id, &plan.prices, &now).await?;
        tx.commit().await.map_err(|error| error.to_string())?;
        Ok(Ok(self
            .get_billing_plan_by_id(&id)
            .await?
            .expect("created plan must exist")))
    }

    pub async fn update_billing_plan(
        &self,
        plan_id: &str,
        patch: BillingPlanPatch,
    ) -> Result<Result<(), String>, String> {
        let new_groups = match patch.group_ids.as_deref() {
            Some(ids) => {
                let ids = canonicalize_group_ids(ids);
                if ids.is_empty() || ids.len() > MAX_GROUP_IDS {
                    return Ok(Err("invalid_plan_groups".to_string()));
                }
                Some(ids)
            }
            None => None,
        };
        let write = self.db.write().await;
        let tx = write.begin().await.map_err(|error| error.to_string())?;
        // Lock referenced groups before the plan row to match delete_group's order.
        if let Some(ids) = new_groups.as_deref()
            && let Err(code) = self.validate_plan_groups(&tx, ids).await?
        {
            return Ok(Err(code));
        }
        let lock_suffix = if self.db.is_postgres() {
            " FOR UPDATE"
        } else {
            ""
        };
        let row = tx
            .query_one_raw(self.db.stmt(
                &format!("SELECT {PLAN_COLUMNS} FROM billing_plans WHERE id = $1{lock_suffix}"),
                vec![plan_id.into()],
            ))
            .await
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "not_found".to_string())?;
        let replace_prices = patch.prices.is_some();
        let prices = if replace_prices {
            Vec::new()
        } else {
            self.load_plan_prices_on(&tx, plan_id).await?
        };
        let input = patch.merge(row_to_plan(&row, prices)?);
        let plan = match validate_plan_input(&input) {
            Ok(plan) => plan,
            Err(code) => return Ok(Err(code)),
        };
        if self
            .plan_name_exists_on(&tx, Some(plan_id), &plan.name)
            .await?
        {
            return Ok(Err("plan_name_exists".to_string()));
        }
        let now = crate::timestamps::rfc3339(Timestamp::now());
        let mut values = plan_common_values(&plan, &now)?;
        values.push(plan_id.into());
        let update = tx
            .execute_raw(self.db.stmt(
                "UPDATE billing_plans SET name = $1, description = $2, limit_5h_nano_usd = $3, limit_24h_nano_usd = $4, limit_7d_nano_usd = $5, limit_30d_nano_usd = $6, group_ids = $7, model_limits = $8, listed = $9, updated_at = $10 WHERE id = $11",
                values,
            ))
            .await;
        if let Err(error) = update {
            let message = error.to_string();
            if is_plan_name_unique_violation(&message) {
                return Ok(Err("plan_name_exists".to_string()));
            }
            return Err(message);
        }
        if replace_prices {
            tx.execute_raw(self.db.stmt(
                "DELETE FROM billing_plan_prices WHERE plan_id = $1",
                vec![plan_id.into()],
            ))
            .await
            .map_err(|error| error.to_string())?;
            self.insert_prices_tx(&tx, plan_id, &plan.prices, &now)
                .await?;
        }
        tx.commit().await.map_err(|error| error.to_string())?;
        Ok(Ok(()))
    }

    pub async fn delete_billing_plan(&self, plan_id: &str) -> Result<Result<(), i64>, String> {
        let write = self.db.write().await;
        let tx = write.begin().await.map_err(|error| error.to_string())?;
        // Plan-granting code creation and reactivation take a shared lock on this row.
        if self.db.is_postgres() {
            tx.query_one_raw(self.db.stmt(
                "SELECT id FROM billing_plans WHERE id = $1 FOR UPDATE",
                vec![plan_id.into()],
            ))
            .await
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "not_found".to_string())?;
        }
        let count = self.active_code_count_tx(&tx, plan_id).await?;
        if count > 0 {
            return Ok(Err(count));
        }
        let deleted = tx
            .execute_raw(self.db.stmt(
                "DELETE FROM billing_plans WHERE id = $1",
                vec![plan_id.into()],
            ))
            .await
            .map_err(|error| error.to_string())?;
        if deleted.rows_affected() == 0 {
            return Err("not_found".to_string());
        }
        tx.execute_raw(self.db.stmt(
            "DELETE FROM billing_plan_prices WHERE plan_id = $1",
            vec![plan_id.into()],
        ))
        .await
        .map_err(|error| error.to_string())?;
        tx.commit().await.map_err(|error| error.to_string())?;
        Ok(Ok(()))
    }
}
