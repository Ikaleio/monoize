use super::account_cache::AccountCache;
use super::request_log_queue::LogQueue;
use super::request_log_sql::{REQUEST_LOG_MIN_ENTRY_BYTES, SpoolRequestLog, entry_bytes};
use super::spool::{initialize_spool, write_failed_batch};
use crate::users::{InsertRequestLog, REQUEST_LOG_STATUS_PENDING};
use dashmap::DashMap;
use jiff::Timestamp;
use std::sync::Arc;
use tokio::sync::{Mutex, Notify};

pub(crate) trait SettlementBarrier: Send + Sync {
    /// Non-blocking check whether `settlement` still has an uncommitted or
    /// recovery-deferred charge. Nudges queued charges to flush immediately.
    fn is_pending(&self, user: &str, settlement: &str) -> bool;
    /// Signalled whenever any charge batch commits or completes recovery.
    fn notify(&self) -> Arc<Notify>;
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum RequestLogAdmissionError {
    #[error("request log spool quota exhausted")]
    QuotaExhausted,
    #[error(
        "request log spool entry quota {configured} bytes is below the minimum {minimum} bytes"
    )]
    EntryQuotaTooSmall { configured: u64, minimum: u64 },
    #[error("request log entry exceeds spool entry quota")]
    EntryTooLarge,
    #[error("request log spool unavailable: {0}")]
    Unavailable(String),
    #[error("request log reservation is invalid or already consumed")]
    InvalidReservation,
    #[error("request log fallback must have a terminal status")]
    InvalidFallback,
}

#[derive(Clone)]
pub struct RequestLogReservation {
    inner: Arc<RequestLogReservationInner>,
}

impl std::fmt::Debug for RequestLogReservation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("RequestLogReservation")
            .field(&self.inner.id)
            .finish()
    }
}

enum ReservationState {
    Unarmed,
    Pending(String),
    Armed(Box<InsertRequestLog>),
    Consumed,
}

struct RequestLogReservationInner {
    id: String,
    terminal_at_us: std::sync::LazyLock<i64>,
    owner: Arc<RequestLogBatcher>,
    state: std::sync::Mutex<ReservationState>,
}

impl RequestLogReservation {
    pub(crate) fn settlement_id(&self) -> &str {
        &self.inner.id
    }

    pub(crate) fn cancel_pending(&self) {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        *state = ReservationState::Consumed;
    }

    pub(crate) fn mark_terminal(&self) -> i64 {
        *self.inner.terminal_at_us
    }

    fn state(
        &self,
        owner: &Arc<LogQueue>,
    ) -> Result<std::sync::MutexGuard<'_, ReservationState>, RequestLogAdmissionError> {
        if !Arc::ptr_eq(owner, &self.inner.owner.queue) {
            return Err(RequestLogAdmissionError::InvalidReservation);
        }
        Ok(self.inner.state.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl Drop for RequestLogReservationInner {
    fn drop(&mut self) {
        let state = self.state.get_mut().unwrap_or_else(|e| e.into_inner());
        let log = match std::mem::replace(state, ReservationState::Consumed) {
            ReservationState::Unarmed | ReservationState::Consumed => return,
            ReservationState::Armed(log) => *log,
            ReservationState::Pending(id) => {
                let Some((_, mut log)) = self.owner.pending_snapshots.remove(&id) else {
                    return;
                };
                log.status = crate::users::REQUEST_LOG_STATUS_ERROR.to_owned();
                log.error_code = Some("request_finalization_aborted".to_owned());
                log.error_http_status = Some(500);
                log
            }
        };
        // Normal completions have a tracked async publisher. Only cancellation
        // of that publisher (or loss of the admission itself) reaches here.
        if let Some(id) = log.request_id.as_ref() {
            self.owner.pending_snapshots.remove(id);
        }
        let mut entry = SpoolRequestLog::from_log(std::mem::take(&mut self.id), log);
        entry.terminal_at_unix_us = Some(*self.terminal_at_us);
        if let Err(error) = self.owner.publish_fallback(entry) {
            tracing::error!(%error, "failed to persist cancelled terminal log");
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum BatcherLimits {
    Live,
    Fixed {
        memory_capacity: usize,
        spool_max_bytes: u64,
        spool_entry_max_bytes: u64,
    },
}

#[derive(Clone)]
pub struct RequestLogBatcher {
    pub(crate) settlements: Option<Arc<dyn SettlementBarrier>>,
    pub(crate) replica_capacity: Option<AccountCache<crate::users::PlanCapacity>>,
    pub(super) queue: Arc<LogQueue>,
    pub(super) flush_lock: Arc<Mutex<()>>,
    limits: BatcherLimits,
    pub(super) spool_dir: Arc<std::path::PathBuf>,
    initialization_error: Option<Arc<str>>,
    pub(super) broadcast: tokio::sync::broadcast::Sender<Vec<InsertRequestLog>>,
    pub(super) pending_snapshots: Arc<DashMap<String, InsertRequestLog>>,
}

impl RequestLogBatcher {
    pub fn pending_bytes(&self) -> u64 {
        self.queue.depth_bytes().0
    }

    /// Return uncommitted in-memory rows and durable replay files separately.
    pub fn pending_counts(&self) -> (usize, usize) {
        self.queue.pending_counts()
    }

    pub(crate) fn release_shutdown_backlog(&self) {
        self.queue.release_shutdown_backlog();
    }

    pub fn new(
        capacity_hint: usize,
        broadcast: tokio::sync::broadcast::Sender<Vec<InsertRequestLog>>,
        pending_snapshots: Arc<DashMap<String, InsertRequestLog>>,
    ) -> Self {
        Self::new_with_spool_dir(capacity_hint, None, broadcast, pending_snapshots)
    }

    pub fn new_with_spool_dir(
        capacity_hint: usize,
        spool_dir_override: Option<std::path::PathBuf>,
        broadcast: tokio::sync::broadcast::Sender<Vec<InsertRequestLog>>,
        pending_snapshots: Arc<DashMap<String, InsertRequestLog>>,
    ) -> Self {
        let o = monoize_core::runtime_settings::current();
        let dir = spool_dir_override
            .unwrap_or_else(|| std::path::PathBuf::from(&o.request_log_spool_dir));
        let mut batcher = Self::new_with_limits(
            capacity_hint.min(o.request_log_buffer_entries),
            dir,
            o.request_log_spool_max_bytes as u64,
            o.request_log_spool_entry_max_bytes as u64,
            broadcast,
            pending_snapshots,
        );
        batcher.limits = BatcherLimits::Live;
        batcher
    }

    fn buffer_limit(&self) -> usize {
        match self.limits {
            BatcherLimits::Live => {
                monoize_core::runtime_settings::current().request_log_buffer_entries
            }
            BatcherLimits::Fixed {
                memory_capacity, ..
            } => memory_capacity,
        }
    }

    fn spool_limit(&self) -> u64 {
        match self.limits {
            BatcherLimits::Live => {
                monoize_core::runtime_settings::current().request_log_spool_max_bytes as u64
            }
            BatcherLimits::Fixed {
                spool_max_bytes, ..
            } => spool_max_bytes,
        }
    }

    pub(super) fn entry_limit(&self) -> u64 {
        match self.limits {
            BatcherLimits::Live => {
                monoize_core::runtime_settings::current().request_log_spool_entry_max_bytes as u64
            }
            BatcherLimits::Fixed {
                spool_entry_max_bytes,
                ..
            } => spool_entry_max_bytes,
        }
    }

    pub fn new_with_limits(
        memory_capacity: usize,
        spool_dir: std::path::PathBuf,
        spool_max_bytes: u64,
        spool_entry_max_bytes: u64,
        broadcast: tokio::sync::broadcast::Sender<Vec<InsertRequestLog>>,
        pending_snapshots: Arc<DashMap<String, InsertRequestLog>>,
    ) -> Self {
        let spool_entry_max_bytes = spool_entry_max_bytes.max(1);
        let (files, initialization_error) =
            match initialize_spool(&spool_dir, spool_entry_max_bytes) {
                Ok(files) => (files, None),
                Err(error) => {
                    tracing::error!(%error, "cannot recover request log spool");
                    (Vec::new(), Some(Arc::<str>::from(error)))
                }
            };
        Self {
            replica_capacity: None,
            queue: Arc::new(LogQueue::with_recovered_files(files)),
            flush_lock: Arc::default(),
            limits: BatcherLimits::Fixed {
                memory_capacity: memory_capacity.max(1),
                spool_max_bytes: spool_max_bytes.max(1),
                spool_entry_max_bytes,
            },
            settlements: None,
            spool_dir: Arc::new(spool_dir),
            initialization_error,
            broadcast,
            pending_snapshots,
        }
    }

    pub(crate) fn ship_notify(&self) -> Arc<Notify> {
        self.queue.ready.clone()
    }

    pub(crate) fn has_full_group(&self, target: usize) -> bool {
        self.queue.has_full_group(target)
    }

    pub(crate) fn journal_dir(&self) -> std::path::PathBuf {
        self.spool_dir.join("charges")
    }

    fn check_available(&self) -> Result<(), RequestLogAdmissionError> {
        if let Some(error) = &self.initialization_error {
            return Err(RequestLogAdmissionError::Unavailable(error.to_string()));
        }
        Ok(())
    }

    /// Issue a settlement ID. Only completed rows take queue space.
    pub fn reserve_terminal_log(&self) -> Result<RequestLogReservation, RequestLogAdmissionError> {
        self.issue_terminal(Arc::new(self.clone()))
    }

    pub(crate) fn reserve_shared(
        self: &Arc<Self>,
    ) -> Result<RequestLogReservation, RequestLogAdmissionError> {
        self.issue_terminal(self.clone())
    }

    fn issue_terminal(
        &self,
        owner: Arc<Self>,
    ) -> Result<RequestLogReservation, RequestLogAdmissionError> {
        let limit = self.entry_limit();
        if limit < REQUEST_LOG_MIN_ENTRY_BYTES {
            return Err(RequestLogAdmissionError::EntryQuotaTooSmall {
                configured: limit,
                minimum: REQUEST_LOG_MIN_ENTRY_BYTES,
            });
        }
        self.check_available()?;
        // A full memory queue spills to disk, so only the durable byte quota
        // can stop admission. Active streams never count against it.
        if self.queue.is_admission_full(self.spool_limit()) {
            return Err(RequestLogAdmissionError::QuotaExhausted);
        }
        Ok(RequestLogReservation {
            inner: Arc::new(RequestLogReservationInner {
                id: uuid::Uuid::new_v4().to_string(),
                terminal_at_us: std::sync::LazyLock::new(|| Timestamp::now().as_microsecond()),
                owner,
                state: std::sync::Mutex::new(ReservationState::Unarmed),
            }),
        })
    }

    pub async fn arm_reserved(
        &self,
        fallback_log: InsertRequestLog,
        reservation: &RequestLogReservation,
    ) -> Result<(), RequestLogAdmissionError> {
        if fallback_log.status == REQUEST_LOG_STATUS_PENDING {
            return Err(RequestLogAdmissionError::InvalidFallback);
        }
        let mut state = reservation.state(&self.queue)?;
        if !matches!(*state, ReservationState::Unarmed) {
            return Err(RequestLogAdmissionError::InvalidReservation);
        }
        *state = ReservationState::Armed(Box::new(fallback_log));
        Ok(())
    }

    pub(crate) fn arm_pending(
        &self,
        id: &str,
        reservation: &RequestLogReservation,
    ) -> Result<(), RequestLogAdmissionError> {
        let mut state = reservation.state(&self.queue)?;
        if !matches!(*state, ReservationState::Unarmed) {
            return Err(RequestLogAdmissionError::InvalidReservation);
        }
        *state = ReservationState::Pending(id.to_owned());
        Ok(())
    }

    pub async fn cancel_reserved(
        &self,
        reservation: &RequestLogReservation,
    ) -> Result<(), RequestLogAdmissionError> {
        let mut state = reservation.state(&self.queue)?;
        if !matches!(
            *state,
            ReservationState::Armed(_) | ReservationState::Pending(_)
        ) {
            return Err(RequestLogAdmissionError::InvalidReservation);
        }
        *state = ReservationState::Consumed;
        Ok(())
    }

    pub async fn push(&self, log: InsertRequestLog) -> Result<(), RequestLogAdmissionError> {
        self.enqueue(log, None).await
    }

    pub async fn push_reserved(
        &self,
        log: InsertRequestLog,
        reservation: RequestLogReservation,
    ) -> Result<(), RequestLogAdmissionError> {
        self.enqueue(log, Some(reservation)).await
    }

    async fn enqueue(
        &self,
        log: InsertRequestLog,
        reservation: Option<RequestLogReservation>,
    ) -> Result<(), RequestLogAdmissionError> {
        self.check_available()?;
        let (id, event) = match reservation.as_ref() {
            Some(r) => (r.inner.id.clone(), r.mark_terminal()),
            None => (
                uuid::Uuid::new_v4().to_string(),
                Timestamp::now().as_microsecond(),
            ),
        };
        let mut entry = SpoolRequestLog::from_log(id, log);
        entry.terminal_at_unix_us = Some(event);
        let max = self.entry_limit().min(self.spool_limit());
        let bytes = match entry_bytes(&entry, max) {
            Err(RequestLogAdmissionError::EntryTooLarge) if reservation.is_some() => {
                entry.tried_providers_json = None;
                entry.error_message = None;
                entry.billing_breakdown_json = None;
                entry.usage_breakdown_json = None;
                metrics::counter!("monoize_request_log_trimmed_total").increment(1);
                entry_bytes(&entry, max)?
            }
            other => other?,
        };
        let mut row = Box::new(entry);
        loop {
            // Register before testing capacity. Do not hold the admission lock
            // across a wait or consume it until publication actually succeeds.
            let space = self.queue.wait_for_space();
            let quota = self.spool_limit();
            {
                let mut state = reservation
                    .as_ref()
                    .map(|r| r.state(&self.queue))
                    .transpose()?;
                if let Some(s) = state.as_deref()
                    && !matches!(s, ReservationState::Armed(_) | ReservationState::Pending(_))
                {
                    return Err(RequestLogAdmissionError::InvalidReservation);
                }
                let limit = self.buffer_limit();
                match self
                    .queue
                    .publish(row, bytes, limit, quota, state.is_some())
                {
                    Ok(()) => {
                        if let Some(s) = state.as_deref_mut() {
                            *s = ReservationState::Consumed;
                        }
                        return Ok(());
                    }
                    Err(_) if bytes > quota => {
                        return Err(RequestLogAdmissionError::QuotaExhausted);
                    }
                    Err(returned) => row = returned,
                }
            }
            if self
                .spill_overflow(&row, reservation.as_ref(), quota)
                .await?
            {
                return Ok(());
            }
            if reservation.is_none() {
                return Err(RequestLogAdmissionError::QuotaExhausted);
            }
            space.await;
        }
    }

    /// Persist a row that does not fit in the memory queue, so a slow database
    /// fills the durable spool instead of rejecting new requests. Returns
    /// `false` when the byte quota has no room or the write fails; admitted
    /// rows then wait for space.
    async fn spill_overflow(
        &self,
        row: &SpoolRequestLog,
        reservation: Option<&RequestLogReservation>,
        quota: u64,
    ) -> Result<bool, RequestLogAdmissionError> {
        let encoded = serde_json::to_vec(std::slice::from_ref(row))
            .map_err(|e| RequestLogAdmissionError::Unavailable(e.to_string()))?;
        let size = encoded.len() as u64;
        // Consume the reservation before the write so no other terminal path
        // can emit the same row; restore it if the write fails.
        let previous = {
            let mut state = reservation.map(|r| r.state(&self.queue)).transpose()?;
            if let Some(s) = state.as_deref()
                && !matches!(s, ReservationState::Armed(_) | ReservationState::Pending(_))
            {
                return Err(RequestLogAdmissionError::InvalidReservation);
            }
            if self.queue.reserve_fallback_spill(size, quota).is_err() {
                return Ok(false);
            }
            state
                .as_deref_mut()
                .map(|s| std::mem::replace(s, ReservationState::Consumed))
        };
        let queue = self.queue.clone();
        let dir = self.spool_dir.clone();
        // Account inside the blocking task so a cancelled caller cannot leak
        // the reserved quota.
        let written = tokio::task::spawn_blocking(move || {
            queue.finish_fallback_spill(size, write_failed_batch(&dir, &encoded))
        })
        .await
        .is_ok_and(|result| result.is_ok());
        if written {
            metrics::counter!("monoize_request_log_spilled_batches_total").increment(1);
            return Ok(true);
        }
        if let (Some(r), Some(previous)) = (reservation, previous) {
            let mut state = r.state(&self.queue)?;
            if matches!(*state, ReservationState::Consumed) {
                *state = previous;
            }
        }
        Ok(false)
    }

    fn publish_fallback(&self, entry: SpoolRequestLog) -> Result<(), RequestLogAdmissionError> {
        let quota = self.spool_limit();
        let bytes = entry_bytes(&entry, self.entry_limit().min(quota))?;
        let Err(row) = self
            .queue
            .publish(Box::new(entry), bytes, self.buffer_limit(), quota, true)
        else {
            return Ok(());
        };
        // Drop cannot await a queue slot. Reserve the actual encoded bytes
        // and spill just this cancelled row, not a slot per active stream.
        let encoded = serde_json::to_vec(&[row])
            .map_err(|e| RequestLogAdmissionError::Unavailable(e.to_string()))?;
        let size = encoded.len() as u64;
        self.queue.reserve_fallback_spill(size, quota)?;
        let file = write_failed_batch(&self.spool_dir, &encoded);
        self.queue.finish_fallback_spill(size, file)
    }
}
