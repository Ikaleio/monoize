use super::*;

impl UserStore {
    /// Recover only charges with no matching terminal row. This never runs the
    /// debit again. Bound the indexed candidate scan BEFORE the anti-join. The latest
    /// committed rows matter even after a long outage with no recent traffic.
    pub(crate) async fn recover_missing_charge_logs(
        &self,
        before: jiff::Timestamp,
    ) -> Result<(), String> {
        use crate::db_cache::{SpoolRequestLog, log_insert_limit, request_log_insert_chunk};
        let cutoff = before - SignedDuration::from_hours(24 * REQUEST_LOG_RETENTION_DAYS);
        let mut through = crate::timestamps::rfc3339(before);
        let mut last_id = String::new();
        // Cover a full in-memory terminal backlog and one maximum charge queue.
        let mut remaining =
            monoize_core::runtime_settings::current().request_log_buffer_entries + 32_768;
        while remaining > 0 {
            let page = remaining.min(1024);
            let rows = self.db.read().query_all_raw(self.db.stmt(
                &format!("WITH recent AS (
                    SELECT created_at, id, idempotency_key, kind FROM billing_ledger
                    WHERE created_at >= $1 AND (created_at, id) < ($2, $3)
                    ORDER BY created_at DESC, id DESC LIMIT {page}
                 ), missing AS (
                    SELECT r.id FROM recent r
                    WHERE r.idempotency_key IS NOT NULL AND r.kind IN ('request_charge','api_key_charge')
                      AND NOT EXISTS (SELECT 1 FROM request_logs l WHERE l.id = r.idempotency_key)
                 )
                 SELECT b.idempotency_key, b.user_id, b.created_at, b.meta_json, b.id
                 FROM missing m JOIN billing_ledger b ON b.id = m.id
                 UNION ALL SELECT NULL, NULL, tail.created_at, NULL, tail.id FROM
                   (SELECT created_at, id FROM recent ORDER BY created_at, id LIMIT 1) tail"),
                vec![crate::timestamps::rfc3339(cutoff).into(), through.into(), last_id.into()],
            )).await.map_err(|e| e.to_string())?;
            if rows.is_empty() {
                break;
            }
            remaining -= page;
            through = String::new();
            last_id = String::new();
            let mut logs = Vec::with_capacity(rows.len());
            for row in rows {
                let Some(cursor) = row
                    .try_get::<Option<String>>("", "idempotency_key")
                    .map_err(|e| e.to_string())?
                else {
                    through = row.try_get("", "created_at").map_err(|e| e.to_string())?;
                    last_id = row.try_get("", "id").map_err(|e| e.to_string())?;
                    continue;
                };
                if uuid::Uuid::parse_str(&cursor).is_err() {
                    continue;
                }
                let raw: String = row.try_get("", "meta_json").map_err(|e| e.to_string())?;
                let Ok(meta) = serde_json::from_str::<Value>(&raw) else {
                    tracing::error!(settlement_id = %cursor, "invalid ledger metadata");
                    continue;
                };
                if meta["settlement_id"].as_str() != Some(cursor.as_str()) {
                    continue;
                }
                let charged: String = row.try_get("", "created_at").map_err(|e| e.to_string())?;
                let at = meta["request_created_at"].as_str().unwrap_or(&charged);
                let Ok(created) = crate::timestamps::parse(at) else {
                    tracing::error!(settlement_id = %cursor, "invalid ledger timestamp");
                    continue;
                };
                if created < cutoff {
                    continue;
                }
                let mut log = SpoolRequestLog {
                    id: cursor.clone(),
                    user_id: row.try_get("", "user_id").map_err(|e| e.to_string())?,
                    request_id: meta["request_id"].as_str().map(str::to_owned),
                    api_key_id: meta["api_key_id"].as_str().map(str::to_owned),
                    model: meta["logical_model"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                    is_stream: meta["is_stream"].as_bool().unwrap_or(false),
                    provider_multiplier: meta["group_billing_ratio"].as_str().map(str::to_owned),
                    status: crate::users::REQUEST_LOG_STATUS_ERROR.to_owned(),
                    error_code: Some("request_log_recovered_from_ledger".to_owned()),
                    error_message: Some("terminal log interrupted after charge commit".to_owned()),
                    created_at: crate::timestamps::rfc3339(created),
                    created_at_unix_ms: created.as_millisecond(),
                    ..Default::default()
                };
                log.apply_charge_meta(&meta);
                logs.push(log);
            }
            for chunk in logs.chunks(log_insert_limit(&self.db)) {
                let (sql, values) = request_log_insert_chunk(chunk.iter());
                let result = self
                    .db
                    .write()
                    .await
                    .execute_raw(self.db.stmt(&sql, values))
                    .await
                    .map_err(|e| e.to_string())?;
                self.db.usage.invalidate(
                    chunk
                        .iter()
                        .map(|log| (log.user_id.as_str(), log.created_at_unix_ms)),
                );
                metrics::counter!("monoize_recovered_charged_admissions_total")
                    .increment(result.rows_affected());
            }
            tokio::task::yield_now().await;
        }
        Ok(())
    }

    pub(crate) fn validate_request_log_model_filter(model: Option<&str>) -> Result<(), String> {
        validate_request_log_model_filter(model)
    }

    pub fn reserve_terminal_request_log(
        &self,
    ) -> Result<crate::db_cache::RequestLogReservation, String> {
        self.request_log_batcher
            .reserve_shared()
            .map_err(|error| error.to_string())
    }

    pub async fn arm_terminal_request_log(
        &self,
        fallback_log: InsertRequestLog,
        reservation: &crate::db_cache::RequestLogReservation,
    ) -> Result<(), String> {
        self.request_log_batcher
            .arm_reserved(fallback_log, reservation)
            .await
            .map_err(|error| error.to_string())
    }

    pub async fn cancel_terminal_request_log(
        &self,
        reservation: &crate::db_cache::RequestLogReservation,
    ) -> Result<(), String> {
        self.request_log_batcher
            .cancel_reserved(reservation)
            .await
            .map_err(|error| error.to_string())
    }

    pub async fn cleanup_expired_request_logs(&self) -> Result<u64, String> {
        let cutoff_unix_ms = (Timestamp::now()
            - SignedDuration::from_hours(24 * REQUEST_LOG_RETENTION_DAYS))
        .as_millisecond();
        self.cleanup_expired_request_logs_batched(
            cutoff_unix_ms,
            if self.db.is_postgres() {
                POSTGRES_RETENTION_BATCH
            } else {
                SQLITE_RETENTION_BATCH
            },
        )
        .await
    }

    /// RL-S9a: delete expired rows in bounded batches. Each batch is one
    /// autocommitted DELETE, so the writer (the SQLite write lock, Postgres
    /// row locks and WAL volume) is held for at most `batch_rows` rows at a
    /// time and request-log flushes can interleave between batches.
    pub(super) async fn cleanup_expired_request_logs_batched(
        &self,
        cutoff_unix_ms: i64,
        batch_rows: u64,
    ) -> Result<u64, String> {
        let sql = format!(
            "DELETE FROM request_logs WHERE id IN (\
             SELECT id FROM request_logs \
             WHERE created_at_unix_ms IS NOT NULL AND created_at_unix_ms < $1 \
             ORDER BY created_at_unix_ms ASC NULLS FIRST, created_at ASC, id ASC \
             LIMIT {batch_rows})"
        );
        let mut total_deleted = 0u64;
        loop {
            let result = self
                .db
                .write()
                .await
                .execute_raw(self.db.stmt(&sql, vec![cutoff_unix_ms.into()]))
                .await
                .map_err(|e| e.to_string())?;
            let deleted = result.rows_affected();
            if deleted != 0 {
                self.db.usage.expire_before(cutoff_unix_ms);
            }
            total_deleted += deleted;
            if deleted < batch_rows {
                return Ok(total_deleted);
            }
        }
    }

    pub async fn cleanup_pending_request_logs(&self) -> Result<u64, String> {
        let result = self.db.write().await
            .execute_raw(self.db.stmt(
                "UPDATE request_logs SET status = 'error', error_code = 'server_shutdown', error_message = 'interrupted by server restart' WHERE status = 'pending'",
                vec![],
            ))
            .await
            .map_err(|e| e.to_string())?;
        if result.rows_affected() != 0 {
            self.db.usage.clear();
        }
        Ok(result.rows_affected())
    }

    pub async fn finalize_request_log(&self, log: InsertRequestLog) -> Result<(), String> {
        self.request_log_batcher
            .push(log)
            .await
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub async fn finalize_reserved_request_log(
        &self,
        log: InsertRequestLog,
        reservation: crate::db_cache::RequestLogReservation,
    ) -> Result<(), String> {
        if log.charge_nano_usd.is_none() {
            self.charges
                .wait_for_settlement(&log.user_id, reservation.settlement_id())
                .await;
        }
        self.request_log_batcher
            .push_reserved(log, reservation)
            .await
            .map_err(|error| error.to_string())
    }

    pub async fn insert_request_log(&self, log: InsertRequestLog) -> Result<(), String> {
        self.request_log_batcher
            .push(log)
            .await
            .map_err(|error| error.to_string())?;
        Ok(())
    }
}
