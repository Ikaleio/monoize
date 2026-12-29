use super::RequestLogBatcher;
use super::metrics::{observe_commit, observe_commit_batch};
use super::spool::write_durable_file;
use crate::db::DbPool;
use jiff::Timestamp;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, Notify};

// ---------------------------------------------------------------------------
// LastUsedBatcher: buffers api_key last_used timestamps, flushes periodically
// ---------------------------------------------------------------------------

/// Touches without a request log to piggyback on wait this long, so one
/// statement covers many keys.
pub(super) const SOLO_FLUSH_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Debug)]
struct LastUse {
    first: Instant,
    latest: Timestamp,
    after_snapshot: Option<Instant>,
}

#[derive(Debug, Clone, Copy)]
enum LastUsedLimits {
    Live,
    Fixed { capacity: usize, flush_chunk: usize },
}

#[derive(Debug, Clone)]
pub struct LastUsedBatcher {
    buffer: Arc<std::sync::Mutex<std::collections::HashMap<String, LastUse>>>,
    pub(super) flush_lock: Arc<Mutex<()>>,
    limits: LastUsedLimits,
    pub(crate) dirty: Arc<Notify>,
}

impl Default for LastUsedBatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl LastUsedBatcher {
    fn capacity(&self) -> usize {
        match self.limits {
            LastUsedLimits::Live => {
                monoize_core::runtime_settings::current().last_used_buffer_entries
            }
            LastUsedLimits::Fixed { capacity, .. } => capacity,
        }
    }

    fn flush_chunk_entries(&self) -> usize {
        match self.limits {
            LastUsedLimits::Live => {
                monoize_core::runtime_settings::current().last_used_flush_chunk_entries
            }
            LastUsedLimits::Fixed { flush_chunk, .. } => flush_chunk,
        }
    }

    pub(super) fn deadline(&self, interval: Duration) -> Option<tokio::time::Instant> {
        let pending = self.buffer.lock().unwrap_or_else(|e| e.into_inner());
        pending
            .values()
            .map(|stamp| stamp.first)
            .min()
            .map(|first| tokio::time::Instant::from_std(first + interval))
    }

    pub fn pending_count(&self) -> usize {
        self.buffer.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    pub fn new() -> Self {
        Self {
            buffer: Arc::default(),
            flush_lock: Arc::default(),
            dirty: Arc::default(),
            limits: LastUsedLimits::Live,
        }
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self::with_limits(
            capacity,
            monoize_core::runtime_settings::current().last_used_flush_chunk_entries,
        )
    }

    pub fn with_limits(capacity: usize, flush_chunk_entries: usize) -> Self {
        Self {
            buffer: Arc::default(),
            flush_lock: Arc::default(),
            dirty: Arc::default(),
            limits: LastUsedLimits::Fixed {
                capacity: capacity.max(1),
                flush_chunk: flush_chunk_entries.clamp(1, 400),
            },
        }
    }

    /// Coalesce by key. Capacity also counts entries awaiting commit or ACK.
    pub fn record(&self, api_key_id: &str, now: Timestamp) {
        let mut pending = self.buffer.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = pending.get_mut(api_key_id) {
            if now > existing.latest {
                existing.latest = now;
                existing.after_snapshot.get_or_insert_with(Instant::now);
            }
            return;
        }
        if pending.len() >= self.capacity() {
            metrics::counter!("monoize_last_used_overflow_total").increment(1);
            return;
        }
        let wake = pending.is_empty();
        pending.insert(
            api_key_id.to_owned(),
            LastUse {
                first: Instant::now(),
                latest: now,
                after_snapshot: None,
            },
        );
        if wake {
            self.dirty.notify_one();
        }
    }

    pub(crate) fn snapshot(&self, limit: usize) -> Vec<(String, Timestamp)> {
        let mut pending = self.buffer.lock().unwrap_or_else(|e| e.into_inner());
        pending
            .iter_mut()
            .take(limit)
            .map(|(key, stamp)| {
                stamp.after_snapshot = None;
                (key.clone(), stamp.latest)
            })
            .collect()
    }

    pub(crate) fn acknowledge(&self, id: &str, through: Timestamp, committed: Instant) {
        if let Some(elapsed) = self.acknowledge_one(id, through, committed) {
            observe_commit("last_used", SOLO_FLUSH_INTERVAL, elapsed);
        }
    }

    fn acknowledge_one(
        &self,
        id: &str,
        through: Timestamp,
        committed: Instant,
    ) -> Option<Duration> {
        let mut pending = self.buffer.lock().unwrap_or_else(|e| e.into_inner());
        let stamp = pending.get_mut(id)?;
        let first = stamp.first;
        if stamp.latest <= through {
            pending.remove(id);
        } else if let Some(next) = stamp.after_snapshot.take() {
            stamp.first = next;
        }
        Some(committed.saturating_duration_since(first))
    }

    pub(super) fn acknowledge_batch(&self, entries: &[(String, Timestamp)], committed: Instant) {
        observe_commit_batch(
            "last_used",
            SOLO_FLUSH_INTERVAL,
            entries
                .iter()
                .filter_map(|(id, through)| self.acknowledge_one(id, *through, committed)),
        );
    }

    /// Keep every snapshot in memory until the matching write commits. A new
    /// timestamp for the same key survives acknowledgement of the old batch.
    pub async fn flush(&self, db: &DbPool) {
        let _ = self.flush_checked(db).await;
    }

    pub(super) async fn flush_checked(&self, db: &DbPool) -> bool {
        let _guard = self.flush_lock.lock().await;
        let entries = self.snapshot(usize::MAX);
        if entries.is_empty() {
            return true;
        }
        for chunk in entries.chunks(self.flush_chunk_entries()) {
            let result = {
                let write = db.write().await;
                execute_last_used_update(db, &*write, chunk).await
            };
            match result {
                Ok(()) => self.acknowledge_batch(chunk, Instant::now()),
                Err(error) => {
                    tracing::warn!(entries = chunk.len(), %error, "last_used batch remains pending");
                    return false;
                }
            }
        }
        true
    }

    pub fn spawn_flush_task(self, db: DbPool, interval: Duration) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            loop {
                self.dirty.notified().await;
                while self.pending_count() > 0 {
                    tokio::time::sleep(interval).await;
                    self.flush(&db).await;
                }
            }
        })
    }

    // Both local UPDATE and replica delivery advance timestamps monotonically.
    // Keep the previous checkpoint until a clean drain or atomic replacement:
    // a crash during startup replay must not forget unacknowledged keys.
    pub(crate) async fn restore(&self, logs: &RequestLogBatcher) -> Result<(), String> {
        let path = logs.spool_dir.join("last-used");
        let bytes = match tokio::fs::read(&path).await {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(format!("read {}: {error}", path.display())),
        };
        let entries: Vec<(String, Timestamp)> = serde_json::from_slice(&bytes)
            .map_err(|error| format!("decode {}: {error}", path.display()))?;
        let first = Instant::now();
        let mut buffer = self.buffer.lock().unwrap_or_else(|e| e.into_inner());
        // Recovery precedes admission; do not truncate a checkpoint if the
        // operator has reduced the live buffer limit since the last run.
        buffer.extend(entries.into_iter().map(|(id, latest)| {
            (
                id,
                LastUse {
                    first,
                    latest,
                    after_snapshot: None,
                },
            )
        }));
        Ok(())
    }

    pub(crate) async fn checkpoint(&self, logs: &RequestLogBatcher) {
        let _guard = self.flush_lock.lock().await;
        let path = logs.spool_dir.join("last-used");
        let pending = self.snapshot(usize::MAX);
        if pending.is_empty() {
            if let Err(error) = tokio::fs::remove_file(&path).await
                && error.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!(%error, "last_used checkpoint may replay already committed timestamps");
            }
            return;
        }
        let count = pending.len();
        let encoded = Arc::new(serde_json::to_vec(&pending).expect("timestamp pairs serialize"));
        drop(pending);
        loop {
            let bytes = encoded.clone();
            let path = path.clone();
            match tokio::task::spawn_blocking(move || write_durable_file(&path, &bytes)).await {
                Ok(Ok(())) => break,
                failure => {
                    tracing::error!(
                        ?failure,
                        count,
                        "cannot persist outstanding last_used timestamps"
                    );
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        }
        tracing::warn!(count, "saved outstanding last_used timestamps for restart");
    }
}

pub(super) const POSTGRES_LAST_USED: &str = "UPDATE api_keys AS k SET last_used_at = v.stamp \
    FROM unnest($1::text[], $2::text[]) AS v(id, stamp) \
    WHERE k.id = v.id AND (k.last_used_at IS NULL OR k.last_used_at < v.stamp)";

pub(super) fn last_used_postgres(entries: &[(String, Timestamp)]) -> (Vec<String>, Vec<String>) {
    entries
        .iter()
        .map(|(id, timestamp)| (id.clone(), crate::timestamps::rfc3339(*timestamp)))
        .unzip()
}

pub(crate) async fn execute_last_used_update(
    db: &DbPool,
    exec: &impl sea_orm::ConnectionTrait,
    entries: &[(String, Timestamp)],
) -> Result<(), sea_orm::DbErr> {
    if db.is_postgres() {
        let (ids, stamps) = last_used_postgres(entries);
        exec.execute_raw(db.stmt(POSTGRES_LAST_USED, vec![ids.into(), stamps.into()]))
            .await?;
    } else {
        let (sql, values) = last_used_bulk_update(entries);
        exec.execute_raw(db.stmt(&sql, values)).await?;
    }
    Ok(())
}

fn last_used_bulk_update(entries: &[(String, Timestamp)]) -> (String, Vec<sea_orm::Value>) {
    use std::fmt::Write as _;
    let mut sql = String::from("UPDATE api_keys SET last_used_at = CASE");
    let mut values = Vec::with_capacity(entries.len().saturating_mul(2));
    for (index, (id, timestamp)) in entries.iter().enumerate() {
        let id_param = index * 2 + 1;
        let timestamp_param = id_param + 1;
        write!(
            sql,
            " WHEN id = ${id_param} AND (last_used_at IS NULL OR last_used_at < ${timestamp_param}) THEN ${timestamp_param}"
        )
        .expect("write to String");
        values.push(id.clone().into());
        values.push(crate::timestamps::rfc3339(*timestamp).into());
    }
    sql.push_str(" ELSE last_used_at END WHERE id IN (");
    for index in 0..entries.len() {
        if index > 0 {
            sql.push_str(", ");
        }
        write!(sql, "${}", index * 2 + 1).expect("write to String");
    }
    sql.push(')');
    (sql, values)
}
