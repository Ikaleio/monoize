use super::*;
use crate::price_sync::{SyncPlan, run_detail_json};

impl ModelPriceStore {
    /// Commit the catalog and its success record together. Return the exact
    /// values written without a fallible read from the post-commit read pool.
    pub(crate) async fn apply_sync_snapshot(
        &self,
        run: &mut PriceSyncRun,
        plan: &SyncPlan,
        registry: &crate::model_registry_store::ModelRegistryStore,
        root: Option<&serde_json::Value>,
    ) -> Result<(), String> {
        let grouped = root
            .map(crate::model_registry_store::group_models_dev_variants)
            .transpose()?;
        let (detail, serialized) = run_detail_json(plan);
        let txn = self.db.begin_write().await.map_err(|e| e.to_string())?;
        self.bulk_upsert_synced_chunks(&txn, &plan.writes).await?;
        if let Some(grouped) = grouped.as_deref() {
            registry.sync_metadata_tx(&txn, grouped).await?;
        }
        let finished_at = Utc::now();
        let updated = txn
            .execute(self.db.stmt(
                "UPDATE price_sync_runs SET status = 'success', finished_at = $2, \
                 inserted = $3, updated = $4, skipped = $5, deleted = $6, detail_json = $7 \
                 WHERE id = $1 AND status = 'running'",
                vec![
                    run.id.as_str().into(),
                    finished_at.to_rfc3339().into(),
                    plan.inserted.into(),
                    plan.updated.into(),
                    plan.skipped.into(),
                    plan.deleted.into(),
                    serialized.into(),
                ],
            ))
            .await
            .map_err(|e| e.to_string())?;
        if updated.rows_affected() != 1 {
            return Err(format!(
                "sync run {} is missing or no longer running",
                run.id
            ));
        }
        // A lost commit acknowledgement can still mean a published catalog.
        let committed = txn.commit().await;
        self.price_cache.invalidate();
        committed.map_err(|e| format!("sync commit not confirmed: {e}"))?;
        run.status = "success".into();
        run.finished_at = Some(finished_at);
        run.inserted = plan.inserted;
        run.updated = plan.updated;
        run.skipped = plan.skipped;
        run.deleted = plan.deleted;
        run.detail_json = detail;
        Ok(())
    }

    async fn bulk_upsert_synced_chunks(
        &self,
        txn: &sea_orm::DatabaseTransaction,
        rows: &[ModelPriceRecord],
    ) -> Result<(), String> {
        // 17 bound values per row; 58 rows keeps every statement below the
        // portable 999-parameter SQLite bound.
        const CHUNK_SIZE: usize = 58;
        for chunk in rows.chunks(CHUNK_SIZE) {
            let mut values: Vec<SeaValue> = Vec::with_capacity(chunk.len() * 17);
            let mut tuples = Vec::with_capacity(chunk.len());
            for record in chunk {
                let start = values.len() + 1;
                let locked_fields_json =
                    serde_json::to_string(&record.locked_fields).map_err(|e| e.to_string())?;
                let billing_expr_json = record
                    .billing_expr
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()
                    .map_err(|e| e.to_string())?;
                let raw_json =
                    serde_json::to_string(&record.raw_json).map_err(|e| e.to_string())?;
                values.extend([
                    record.model_id.clone().into(),
                    record.billing_mode.clone().into(),
                    record.input_usd_per_1m.clone().into(),
                    record.output_usd_per_1m.clone().into(),
                    record.cache_read_usd_per_1m.clone().into(),
                    record.cache_write_usd_per_1m.clone().into(),
                    record.cache_write_1h_usd_per_1m.clone().into(),
                    record.reasoning_usd_per_1m.clone().into(),
                    record.per_request_usd.clone().into(),
                    billing_expr_json.into(),
                    record.source.clone().into(),
                    locked_fields_json.into(),
                    raw_json.into(),
                    SeaValue::Int(Some(if record.enabled { 1 } else { 0 })),
                    record.updated_at.to_rfc3339().into(),
                    record.cache_write_30m_usd_per_1m.clone().into(),
                    record.cache_write_12h_usd_per_1m.clone().into(),
                ]);
                let placeholders = (start..start + 17)
                    .map(|index| format!("${index}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                tuples.push(format!("({placeholders})"));
            }
            if tuples.is_empty() {
                continue;
            }
            txn.execute(self.db.stmt(
                &format!(
                    "INSERT INTO model_prices ({MODEL_PRICE_COLUMNS}) VALUES {} \
                         ON CONFLICT(model_id) DO UPDATE SET \
                           billing_mode=excluded.billing_mode, \
                           input_usd_per_1m=excluded.input_usd_per_1m, \
                           output_usd_per_1m=excluded.output_usd_per_1m, \
                           cache_read_usd_per_1m=excluded.cache_read_usd_per_1m, \
                           cache_write_usd_per_1m=excluded.cache_write_usd_per_1m, \
                           cache_write_1h_usd_per_1m=excluded.cache_write_1h_usd_per_1m, \
                           cache_write_30m_usd_per_1m=excluded.cache_write_30m_usd_per_1m, \
                           cache_write_12h_usd_per_1m=excluded.cache_write_12h_usd_per_1m, \
                           reasoning_usd_per_1m=excluded.reasoning_usd_per_1m, \
                           per_request_usd=excluded.per_request_usd, \
                           billing_expr=excluded.billing_expr, \
                           source=excluded.source, \
                           locked_fields=excluded.locked_fields, \
                           raw_json=excluded.raw_json, \
                           enabled=excluded.enabled, \
                           updated_at=excluded.updated_at",
                    tuples.join(", ")
                ),
                values,
            ))
            .await
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// MP-Y16: inserts one run row with `status = "running"`.
    pub async fn insert_sync_run(&self, source: &str) -> Result<PriceSyncRun, String> {
        let run = PriceSyncRun {
            id: uuid::Uuid::new_v4().to_string(),
            source: source.to_string(),
            status: "running".to_string(),
            started_at: Utc::now(),
            finished_at: None,
            inserted: 0,
            updated: 0,
            skipped: 0,
            deleted: 0,
            error: None,
            detail_json: serde_json::json!({}),
        };
        self.db
            .write()
            .await
            .execute(self.db.stmt(
                "INSERT INTO price_sync_runs \
                 (id, source, status, started_at, finished_at, inserted, updated, skipped, \
                  deleted, error, detail_json) \
                 VALUES ($1, $2, $3, $4, NULL, 0, 0, 0, 0, NULL, '{}')",
                vec![
                    run.id.clone().into(),
                    run.source.clone().into(),
                    run.status.clone().into(),
                    run.started_at.to_rfc3339().into(),
                ],
            ))
            .await
            .map_err(|e| e.to_string())?;
        Ok(run)
    }

    /// Never overwrite a committed success after an ambiguous commit error.
    pub(crate) async fn fail_running_sync(&self, id: &str, error: &str) -> Result<(), String> {
        self.db
            .write()
            .await
            .execute(self.db.stmt(
                "UPDATE price_sync_runs SET status = 'failed', finished_at = $2, error = $3 \
                 WHERE id = $1 AND status = 'running'",
                vec![id.into(), Utc::now().to_rfc3339().into(), error.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// MP-A5: most recent runs first, bounded limit.
    pub async fn list_sync_runs(&self, limit: u64) -> Result<Vec<PriceSyncRun>, String> {
        let limit = limit.clamp(1, 100);
        let rows = self
            .db
            .read()
            .query_all(self.db.stmt(
                &format!(
                    "SELECT id, source, status, started_at, finished_at, inserted, updated, \
                     skipped, deleted, error, detail_json FROM price_sync_runs \
                     ORDER BY started_at DESC LIMIT {limit}"
                ),
                vec![],
            ))
            .await
            .map_err(|e| e.to_string())?;
        rows.iter().map(row_to_sync_run).collect()
    }
}

fn row_to_sync_run(row: &QueryResult) -> Result<PriceSyncRun, String> {
    let started_at_raw: String = row.try_get("", "started_at").map_err(|e| e.to_string())?;
    let finished_at_raw: Option<String> =
        row.try_get("", "finished_at").map_err(|e| e.to_string())?;
    let detail_raw: String = row.try_get("", "detail_json").map_err(|e| e.to_string())?;
    Ok(PriceSyncRun {
        id: row.try_get("", "id").map_err(|e| e.to_string())?,
        source: row.try_get("", "source").map_err(|e| e.to_string())?,
        status: row.try_get("", "status").map_err(|e| e.to_string())?,
        started_at: parse_time(&started_at_raw, "started_at")?,
        finished_at: finished_at_raw
            .map(|raw| parse_time(&raw, "finished_at"))
            .transpose()?,
        inserted: row.try_get("", "inserted").map_err(|e| e.to_string())?,
        updated: row.try_get("", "updated").map_err(|e| e.to_string())?,
        skipped: row.try_get("", "skipped").map_err(|e| e.to_string())?,
        deleted: row.try_get("", "deleted").map_err(|e| e.to_string())?,
        error: row.try_get("", "error").map_err(|e| e.to_string())?,
        detail_json: serde_json::from_str(&detail_raw)
            .map_err(|error| format!("invalid detail_json: {error}"))?,
    })
}
