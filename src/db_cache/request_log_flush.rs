use super::last_used::{LastUsedBatcher, execute_last_used_update};
use super::metrics::observe_log_commit_batch;
use super::request_log_queue::{Delivery, NextDelivery};
use super::request_log_sql::{
    MeteringSink, POSTGRES_LOG_BATCH, POSTGRES_LOG_INTERVAL, REQUEST_LOG_GROUP,
    REQUEST_LOG_RETRY_INITIAL_DELAY, REQUEST_LOG_RETRY_MAX_DELAY, SpoolRequestLog,
    log_insert_limit, postgres_log_args, postgres_log_sql, reconcile_aborted_charges,
    request_log_insert_chunk,
};
use super::request_logs::RequestLogBatcher;
use super::spool::{SpoolFileRef, encode_batch_segments, read_failed_batch, write_failed_batches};
use crate::db::DbPool;
use jiff::Timestamp;
use std::time::{Duration, Instant};

impl RequestLogBatcher {
    async fn promote_ready_held_locked(&self) -> Option<bool> {
        let guard = self.flush_lock.lock().await;
        if self.queue.is_background_flush_stopped() {
            return None;
        }
        Some(
            self.queue
                .promote_ready_held(&guard, |log| self.is_settlement_pending(log)),
        )
    }

    async fn requeue_held_locked(&self, promote_memory: bool) -> bool {
        let guard = self.flush_lock.lock().await;
        if !self.queue.requeue_quarantined_if_running(&guard) {
            return false;
        }
        if promote_memory {
            self.queue
                .promote_ready_held(&guard, |log| self.is_settlement_pending(log));
        }
        true
    }

    fn is_settlement_pending(&self, log: &SpoolRequestLog) -> bool {
        let Some(settlements) = &self.settlements else {
            return false;
        };
        log.charge_nano_usd.is_none()
            && log.status != crate::users::REQUEST_LOG_STATUS_SUCCESS
            && settlements.is_pending(&log.user_id, &log.id)
    }

    async fn take_chunk(&self, limit: usize) -> Result<Option<Delivery<'_>>, String> {
        match self.queue.next_delivery(limit) {
            None => Ok(None),
            Some(NextDelivery::Memory(batch)) => Ok(Some(batch)),
            Some(NextDelivery::Disk(files)) => {
                let max = self.entry_limit();
                let (files, logs) =
                    tokio::task::spawn_blocking(move || read_failed_batch(files, max))
                        .await
                        .map_err(|e| e.to_string())??;
                Ok(Some(Delivery::disk(&self.queue, logs, files)))
            }
        }
    }

    async fn spill_segments(&self, logs: &[SpoolRequestLog]) -> Result<Vec<SpoolFileRef>, String> {
        let segments = encode_batch_segments(logs, self.entry_limit())?;
        let dir = self.spool_dir.clone();
        tokio::task::spawn_blocking(move || write_failed_batches(&dir, &segments))
            .await
            .map_err(|e| e.to_string())?
    }

    async fn spill(&self, batch: &mut Delivery<'_>) -> Result<(), String> {
        if batch.is_disk() {
            return Ok(());
        }
        let files = self.spill_segments(batch.logs()).await?;
        let count = files.len() as u64;
        batch.release_memory(files);
        metrics::counter!("monoize_request_log_spilled_batches_total").increment(count);
        self.report_depth();
        Ok(())
    }

    fn report_depth(&self) {
        let (pending, disk) = self.queue.depth_bytes();
        metrics::gauge!("monoize_request_log_spool_bytes").set(disk as f64);
        metrics::gauge!("monoize_request_log_pending_bytes").set(pending as f64);
    }

    fn broadcast_committed(&self, logs: &[SpoolRequestLog]) {
        for log in logs {
            if log.status != crate::users::REQUEST_LOG_STATUS_PENDING
                && let Some(id) = log.request_id.as_deref()
            {
                self.pending_snapshots.remove(id);
            }
        }
        if !logs.is_empty() && self.broadcast.receiver_count() != 0 {
            let rows = logs.iter().map(SpoolRequestLog::to_insert_log).collect();
            let _ = self.broadcast.send(rows);
        }
    }

    async fn acknowledge(&self, batch: &mut Delivery<'_>) -> Result<(), String> {
        if let Some(files) = batch.disk_files() {
            let files = files.to_vec();
            let (count, error) = tokio::task::spawn_blocking(move || {
                for (i, file) in files.iter().enumerate() {
                    if let Err(e) = std::fs::remove_file(&file.path)
                        && e.kind() != std::io::ErrorKind::NotFound
                    {
                        return (i, Some(e.to_string()));
                    }
                }
                (files.len(), None)
            })
            .await
            .map_err(|e| e.to_string())?;
            self.queue.acknowledge_disk_files(count);
            if let Some(error) = error {
                return Err(error);
            }
        } else {
            batch.release_memory(Vec::new());
        }
        self.report_depth();
        Ok(())
    }

    async fn commit_batch(
        &self,
        db: &DbPool,
        logs: &mut [SpoolRequestLog],
        replay: bool,
        last_used: Option<&LastUsedBatcher>,
    ) -> Result<(), String> {
        use sea_orm::ConnectionTrait;
        reconcile_aborted_charges(db, logs, replay).await?;
        let locked =
            last_used.and_then(|batcher| batcher.flush_lock.try_lock().ok().map(|g| (batcher, g)));
        let stamps = locked
            .as_ref()
            .map(|(batcher, _)| {
                batcher.snapshot(
                    crate::runtime_settings::current()
                        .last_used_flush_chunk_entries
                        .min(400),
                )
            })
            .unwrap_or_default();
        let limit = log_insert_limit(db);
        if db.is_postgres() {
            let sql = postgres_log_sql(!stamps.is_empty());
            let args = postgres_log_args(logs, &stamps).map_err(|e| e.to_string())?;
            sqlx::query_with(sql, args)
                .execute(db.write().await.get_postgres_connection_pool())
                .await
                .map_err(|e| e.to_string())?;
            metrics::counter!("monoize_pg_request_log_batches_total").increment(1);
        } else if stamps.is_empty() && logs.len() <= limit {
            let (sql, values) = request_log_insert_chunk(logs.iter());
            db.write()
                .await
                .execute_raw(db.stmt(&sql, values))
                .await
                .map_err(|e| e.to_string())?;
        } else {
            // One WAL commit for the whole group, including coalesced API key
            // timestamps. SQLite needs multiple statements only for bind limits.
            let tx = db.begin_write().await.map_err(|e| e.to_string())?;
            for chunk in logs.chunks(limit) {
                let (sql, values) = request_log_insert_chunk(chunk.iter());
                tx.execute_raw(db.stmt(&sql, values))
                    .await
                    .map_err(|e| e.to_string())?;
            }
            if !stamps.is_empty() {
                execute_last_used_update(db, &*tx, &stamps)
                    .await
                    .map_err(|e| e.to_string())?;
            }
            tx.commit().await.map_err(|e| e.to_string())?;
        }
        let committed = Timestamp::now().as_microsecond();
        if let Some((batcher, _guard)) = locked {
            batcher.acknowledge_batch(&stamps, Instant::now());
        }
        observe_log_commit_batch(logs, committed);
        db.usage.invalidate(
            logs.iter()
                .map(|log| (log.user_id.as_str(), log.created_at_unix_ms)),
        );
        self.broadcast_committed(logs);
        Ok(())
    }

    async fn flush_chunk(
        &self,
        db: &DbPool,
        last_used: Option<&LastUsedBatcher>,
        allow_stopped: bool,
    ) -> Result<bool, String> {
        let guard = self.flush_lock.lock().await;
        if !allow_stopped && self.queue.is_background_flush_stopped() {
            return Ok(false);
        }
        self.queue
            .promote_ready_held(&guard, |log| self.is_settlement_pending(log));
        let limit = if db.is_postgres() {
            POSTGRES_LOG_BATCH
        } else {
            REQUEST_LOG_GROUP
        };
        let Some(mut batch) = self.take_chunk(limit).await? else {
            return Ok(false);
        };
        // Only hold the specific log rows whose settlement has not committed yet,
        // so one in-flight or deferred charge never stalls unrelated logs.
        let disk_held = if self.settlements.is_some() {
            match batch.partition_pending(|log| self.is_settlement_pending(log)) {
                Ok(held) => held,
                Err(has_more) => return Ok(has_more),
            }
        } else {
            Vec::new()
        };
        let replay = batch.is_disk();
        if let Err(error) = self
            .commit_batch(db, batch.logs_mut(), replay, last_used)
            .await
        {
            if let Err(spill) = self.spill(&mut batch).await {
                return Err(format!("{error}; batch remains in memory: {spill}"));
            }
            return Err(error);
        }
        if !disk_held.is_empty() {
            // Persist the still-held subset BEFORE unlinking the original disk
            // batch so a crash in between cannot lose the deferred logs.
            let files = self.spill_segments(&disk_held).await?;
            self.queue.record_quarantined_spills(files);
        }
        self.acknowledge(&mut batch).await?;
        Ok(true)
    }

    pub async fn flush(&self, db: &DbPool) {
        if let Err(error) = self.flush_chunk(db, None, true).await {
            tracing::warn!(%error, "request log flush failed; retaining batch");
        }
    }

    pub(crate) async fn flush_all(&self, db: &DbPool) {
        {
            // Acquire flush_lock first so any in-progress background promotion
            // finishes and returns rows before shutdown inspects the queues.
            let guard = self.flush_lock.lock().await;
            self.queue.begin_shutdown_drain(&guard);
        }
        loop {
            match self.flush_chunk(db, None, true).await {
                Ok(true) => continue,
                Ok(false) => {
                    self.persist_remaining().await;
                    break;
                }
                Err(error) => {
                    tracing::warn!(%error, "request log drain failed; preserving remaining batches");
                    self.persist_remaining().await;
                    break;
                }
            }
        }
    }

    pub(crate) async fn persist_remaining(&self) {
        let _guard = self.flush_lock.lock().await;
        let mut retry = REQUEST_LOG_RETRY_INITIAL_DELAY;
        while let Some(mut batch) = self.queue.take_memory(POSTGRES_LOG_BATCH, true) {
            while let Err(error) = self.spill(&mut batch).await {
                tracing::error!(%error, "cannot persist outstanding request logs; retrying");
                tokio::time::sleep(retry).await;
                retry = (retry * 2).min(REQUEST_LOG_RETRY_MAX_DELAY);
            }
        }
    }

    pub(crate) async fn ship_via(&self, max_entries: usize, sink: &dyn MeteringSink) -> usize {
        let _guard = self.flush_lock.lock().await;
        let mut batch = match self
            .take_chunk(max_entries.clamp(1, POSTGRES_LOG_BATCH))
            .await
        {
            Ok(Some(batch)) => batch,
            Ok(None) => return 0,
            Err(error) => {
                tracing::warn!(%error, "request log shipment read failed");
                return 0;
            }
        };
        let count = batch.logs().len();
        if let Err(error) = sink.deliver(batch.logs()).await {
            tracing::warn!(%error, count, "metering sink rejected request-log batch");
            if let Err(error) = self.spill(&mut batch).await {
                tracing::error!(%error, "retaining failed shipment in memory");
            }
            return 0;
        }
        self.broadcast_committed(batch.logs());
        if let Err(error) = self.acknowledge(&mut batch).await {
            tracing::warn!(%error, "request log cleanup failed");
            return 0;
        }
        count
    }

    pub fn spawn_flush_task(self, db: DbPool, interval: Duration) -> tokio::task::JoinHandle<()> {
        self.spawn_group_flush(db, interval, None)
    }

    pub(crate) fn spawn_group_flush(
        self,
        db: DbPool,
        interval: Duration,
        last_used: Option<LastUsedBatcher>,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            use tokio::time::{Instant as Clock, sleep_until};
            // A separate, shorter key deadline would force the combined
            // statement out early on every busy API key.
            let interval = if db.is_postgres() && last_used.is_some() {
                POSTGRES_LOG_INTERVAL
            } else {
                interval
            };
            const SOLO_LAST_USED_INTERVAL: Duration = Duration::from_secs(5);
            let settlement_notify = self.settlements.as_ref().map(|s| s.notify());
            let mut retry = REQUEST_LOG_RETRY_INITIAL_DELAY;
            let mut stamps_retry = REQUEST_LOG_RETRY_INITIAL_DELAY;
            let mut retry_stamps = None;
            loop {
                let Some(sched) = self.queue.flush_schedule(interval) else {
                    return;
                };
                // Anchor to the oldest unacknowledged event, not the wakeup
                // time after a busy worker or the preceding group commit.
                // Solo last_used touches (without request logs) flush on a
                // calmer interval while request-log commits still piggyback them.
                let stamps_due = last_used
                    .as_ref()
                    .and_then(|batcher| batcher.deadline(SOLO_LAST_USED_INTERVAL))
                    .map(|at| at.max(retry_stamps.unwrap_or(at)));
                let now = Clock::now();
                if sched
                    .log_due
                    .is_some_and(|at| at <= now || stamps_due.is_some_and(|due| due <= now))
                {
                    match self.flush_chunk(&db, last_used.as_ref(), false).await {
                        Ok(_) => {
                            retry = REQUEST_LOG_RETRY_INITIAL_DELAY;
                            stamps_retry = REQUEST_LOG_RETRY_INITIAL_DELAY;
                            retry_stamps = None;
                        }
                        Err(error) => {
                            tracing::warn!(%error, "request log group commit failed; retaining batch");
                            tokio::time::sleep(retry).await;
                            retry = (retry * 2).min(REQUEST_LOG_RETRY_MAX_DELAY);
                        }
                    }
                    continue;
                }
                if stamps_due.is_some_and(|at| at <= now)
                    && let Some(batcher) = &last_used
                {
                    if batcher.flush_checked(&db).await {
                        stamps_retry = REQUEST_LOG_RETRY_INITIAL_DELAY;
                        retry_stamps = None;
                    } else {
                        retry_stamps = Some(Clock::now() + stamps_retry);
                        stamps_retry = (stamps_retry * 2).min(REQUEST_LOG_RETRY_MAX_DELAY);
                    }
                    continue;
                }
                let deadline = sched.log_due.into_iter().chain(stamps_due).min();
                if sched.has_held
                    && let Some(notify) = settlement_notify.as_ref()
                {
                    let settlement_wait = notify.notified();
                    tokio::pin!(settlement_wait);
                    // Register before re-checking so a commit between flush_chunk
                    // and select! cannot strand a held log.
                    settlement_wait.as_mut().enable();
                    match self.promote_ready_held_locked().await {
                        None => return,
                        Some(true) => continue,
                        Some(false) => {}
                    }
                    let disk_deadline = sched
                        .has_quarantined_disk
                        .then(|| Clock::now() + Duration::from_millis(200));
                    let deadline = deadline.into_iter().chain(disk_deadline).min();
                    tokio::select! {
                        _ = self.queue.ready.notified() => {},
                        _ = async { last_used.as_ref().unwrap().dirty.notified().await }, if last_used.is_some() => {},
                        _ = &mut settlement_wait => {
                            if !self.requeue_held_locked(true).await {
                                return;
                            }
                        },
                        _ = async { sleep_until(deadline.unwrap()).await }, if deadline.is_some() => {
                            if disk_deadline.is_some_and(|at| Clock::now() >= at)
                                && !self.requeue_held_locked(false).await
                            {
                                return;
                            }
                        },
                    }
                } else {
                    tokio::select! {
                        _ = self.queue.ready.notified() => {},
                        _ = async { last_used.as_ref().unwrap().dirty.notified().await }, if last_used.is_some() => {},
                        _ = async { sleep_until(deadline.unwrap()).await }, if deadline.is_some() => {},
                    }
                }
            }
        })
    }
}
