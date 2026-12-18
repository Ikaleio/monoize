use super::request_log_sql::{REQUEST_LOG_BATCH_BYTES, REQUEST_LOG_GROUP, SpoolRequestLog};
use super::request_logs::RequestLogAdmissionError;
use super::spool::SpoolFileRef;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{MutexGuard, Notify};

pub(super) struct FlushSchedule {
    pub(super) log_due: Option<tokio::time::Instant>,
    pub(super) has_held: bool,
    pub(super) has_quarantined_disk: bool,
}

pub(super) enum NextDelivery<'a> {
    Memory(Delivery<'a>),
    Disk(Vec<SpoolFileRef>),
}

enum DeliveryPlan {
    Memory(MemoryBatch),
    Disk(Vec<SpoolFileRef>),
}

#[derive(Default)]
struct MemoryBatch {
    logs: Vec<SpoolRequestLog>,
    sizes: Vec<u64>,
}

enum DeliverySource {
    Memory(Vec<u64>),
    Disk(Vec<SpoolFileRef>),
}

// Keep ownership across await points, including cancellation of replica POSTs.
// Disk entries remain indexed until the sink ACK and successful unlink.
pub(super) struct Delivery<'a> {
    queue: &'a LogQueue,
    logs: Vec<SpoolRequestLog>,
    source: DeliverySource,
}

impl Drop for Delivery<'_> {
    fn drop(&mut self) {
        if let DeliverySource::Memory(sizes) = &mut self.source
            && !self.logs.is_empty()
        {
            self.queue.lock().stash_memory_retry(MemoryBatch {
                logs: std::mem::take(&mut self.logs),
                sizes: std::mem::take(sizes),
            });
        }
    }
}

impl<'a> Delivery<'a> {
    pub(super) fn disk(
        queue: &'a LogQueue,
        logs: Vec<SpoolRequestLog>,
        files: Vec<SpoolFileRef>,
    ) -> Self {
        Self {
            queue,
            logs,
            source: DeliverySource::Disk(files),
        }
    }

    pub(super) fn is_disk(&self) -> bool {
        matches!(self.source, DeliverySource::Disk(_))
    }

    pub(super) fn logs(&self) -> &[SpoolRequestLog] {
        &self.logs
    }

    pub(super) fn logs_mut(&mut self) -> &mut [SpoolRequestLog] {
        &mut self.logs
    }

    pub(super) fn disk_files(&self) -> Option<&[SpoolFileRef]> {
        match &self.source {
            DeliverySource::Disk(files) => Some(files),
            DeliverySource::Memory(_) => None,
        }
    }

    /// Separate logs whose settlement has not committed yet from ready rows.
    /// Runs `is_pending` outside the queue lock to preserve lock ordering with
    /// `ChargeQueue`. Returns `Err(has_more_work)` if the entire batch was held
    /// or quarantined.
    pub(super) fn partition_pending(
        &mut self,
        mut is_pending: impl FnMut(&SpoolRequestLog) -> bool,
    ) -> Result<Vec<SpoolRequestLog>, bool> {
        if !self.logs.iter().any(&mut is_pending) {
            return Ok(Vec::new());
        }
        match &mut self.source {
            DeliverySource::Memory(sizes) => {
                let mut ready_logs = Vec::with_capacity(self.logs.len());
                let mut ready_sizes = Vec::with_capacity(sizes.len());
                let mut held = Vec::new();
                for (log, size) in std::mem::take(&mut self.logs)
                    .into_iter()
                    .zip(std::mem::take(sizes))
                {
                    if is_pending(&log) {
                        held.push((Box::new(log), size));
                    } else {
                        ready_logs.push(log);
                        ready_sizes.push(size);
                    }
                }
                self.logs = ready_logs;
                *sizes = ready_sizes;
                let mut q = self.queue.lock();
                q.park_held_memory(held);
                if self.logs.is_empty() {
                    return Err(q.has_runnable_work());
                }
                Ok(Vec::new())
            }
            DeliverySource::Disk(files) => {
                let mut ready_logs = Vec::with_capacity(self.logs.len());
                let mut disk_held = Vec::new();
                for log in std::mem::take(&mut self.logs) {
                    if is_pending(&log) {
                        disk_held.push(log);
                    } else {
                        ready_logs.push(log);
                    }
                }
                self.logs = ready_logs;
                if self.logs.is_empty() {
                    // Quarantine only these held file(s) so subsequent ready
                    // disk files continue draining without starvation.
                    return Err(self.queue.lock().quarantine_front_files(files.len()));
                }
                Ok(disk_held)
            }
        }
    }

    pub(super) fn release_memory(&mut self, spills: Vec<SpoolFileRef>) {
        let DeliverySource::Memory(sizes) = &mut self.source else {
            return;
        };
        let bytes: u64 = sizes.iter().sum();
        self.queue
            .lock()
            .release_memory_batch(self.logs.len(), bytes, spills);
        self.queue.space.notify_waiters();
        self.logs.clear();
        sizes.clear();
    }
}

#[derive(Default)]
pub(super) struct LogQueue {
    state: std::sync::Mutex<QueueState>,
    pub(super) ready: Arc<Notify>,
    space: Notify,
}

#[derive(Default)]
struct QueueState {
    // Includes memory batches in delivery and held logs until commit, ACK, or durable spill.
    slots: usize,
    first: Option<tokio::time::Instant>,
    pending: u64,
    disk: u64,
    entries: VecDeque<(Box<SpoolRequestLog>, u64)>,
    held: VecDeque<(Box<SpoolRequestLog>, u64)>,
    retry: Option<MemoryBatch>,
    files: VecDeque<SpoolFileRef>,
    quarantined_files: VecDeque<SpoolFileRef>,
    replay_next: bool,
    shutdown_backlog: bool,
    stop_background_flush: bool,
}

impl QueueState {
    fn from_recovered_files(files: Vec<SpoolFileRef>) -> Self {
        let disk = files.iter().map(|file| file.bytes).sum();
        Self {
            pending: disk,
            disk,
            files: files.into(),
            ..Default::default()
        }
    }

    fn enqueue_memory(
        &mut self,
        log: Box<SpoolRequestLog>,
        bytes: u64,
        limit: usize,
        quota: u64,
        admitted: bool,
    ) -> Result<bool, Box<SpoolRequestLog>> {
        // Once admission has stopped, an already admitted terminal must not
        // wait forever behind a full, undeliverable spool. These rows already
        // exist in the blocked publishers; transfer ownership to the drainer.
        if (self.slots >= limit || bytes > quota.saturating_sub(self.pending))
            && !(admitted && self.shutdown_backlog)
        {
            return Err(log);
        }
        self.slots += 1;
        self.pending += bytes;
        self.first.get_or_insert_with(tokio::time::Instant::now);
        self.entries.push_back((log, bytes));
        Ok(self.entries.len() == 1 || self.entries.len() >= REQUEST_LOG_GROUP)
    }

    fn reserve_fallback_spill(
        &mut self,
        size: u64,
        quota: u64,
    ) -> Result<(), RequestLogAdmissionError> {
        if size > quota.saturating_sub(self.pending) {
            return Err(RequestLogAdmissionError::QuotaExhausted);
        }
        self.pending += size;
        Ok(())
    }

    fn finish_fallback_spill(
        &mut self,
        size: u64,
        file: Result<SpoolFileRef, String>,
    ) -> Result<(), RequestLogAdmissionError> {
        match file {
            Ok(file) => {
                self.disk += size;
                self.files.push_back(file);
                Ok(())
            }
            Err(error) => {
                self.pending -= size;
                Err(RequestLogAdmissionError::Unavailable(error))
            }
        }
    }

    fn stash_memory_retry(&mut self, batch: MemoryBatch) {
        self.retry = Some(batch);
    }

    fn release_memory_batch(&mut self, count: usize, bytes: u64, spills: Vec<SpoolFileRef>) {
        self.slots -= count;
        self.pending -= bytes;
        for file in spills {
            self.pending += file.bytes;
            self.disk += file.bytes;
            self.files.push_back(file);
        }
        self.replay_next = !self.files.is_empty();
    }

    fn complete_disk_files(&mut self, count: usize) {
        for _ in 0..count {
            let file = self.files.pop_front().expect("serialized disk delivery");
            self.pending -= file.bytes;
            self.disk -= file.bytes;
        }
    }

    fn push_quarantined_files(&mut self, files: Vec<SpoolFileRef>) {
        for file in files {
            self.pending += file.bytes;
            self.disk += file.bytes;
            self.quarantined_files.push_back(file);
        }
    }

    fn quarantine_front_files(&mut self, count: usize) -> bool {
        for _ in 0..count {
            let file = self.files.pop_front().expect("serialized disk delivery");
            self.quarantined_files.push_back(file);
        }
        self.replay_next = !self.files.is_empty();
        self.has_runnable_work()
    }

    fn restore_quarantined_files(&mut self) {
        if !self.quarantined_files.is_empty() {
            let mut quarantined = std::mem::take(&mut self.quarantined_files);
            self.files.append(&mut quarantined);
            self.replay_next = !self.files.is_empty();
        }
    }

    fn park_held_memory(&mut self, held: Vec<(Box<SpoolRequestLog>, u64)>) {
        if !held.is_empty() {
            self.held.extend(held);
        }
    }

    fn take_held(&mut self) -> VecDeque<(Box<SpoolRequestLog>, u64)> {
        std::mem::take(&mut self.held)
    }

    fn restore_held_partition(
        &mut self,
        ready: Vec<(Box<SpoolRequestLog>, u64)>,
        mut still_held: VecDeque<(Box<SpoolRequestLog>, u64)>,
    ) -> bool {
        if !still_held.is_empty() {
            still_held.append(&mut self.held);
            self.held = still_held;
        }
        let promoted = !ready.is_empty();
        if promoted {
            for item in ready.into_iter().rev() {
                self.entries.push_front(item);
            }
            self.first.get_or_insert_with(tokio::time::Instant::now);
        }
        promoted
    }

    fn pop_memory_batch(
        &mut self,
        limit: usize,
        max_bytes: u64,
        include_held: bool,
    ) -> Option<MemoryBatch> {
        if let Some(retry) = self.retry.take() {
            return Some(retry);
        }
        let source = if !self.entries.is_empty() {
            &mut self.entries
        } else if include_held && !self.held.is_empty() {
            &mut self.held
        } else {
            return None;
        };
        let mut logs = Vec::with_capacity(limit.min(source.len()));
        let mut sizes = Vec::with_capacity(limit.min(source.len()));
        let mut bytes = 0;
        while logs.len() < limit
            && let Some((_, size)) = source.front()
        {
            if !logs.is_empty() && bytes + *size > max_bytes {
                break;
            }
            let (log, size) = source.pop_front().expect("front exists");
            bytes += size;
            logs.push(*log);
            sizes.push(size);
        }
        if self.entries.is_empty() {
            self.first = None;
        }
        Some(MemoryBatch { logs, sizes })
    }

    fn peek_disk_files(&self, limit: usize, max_bytes: u64) -> Option<Vec<SpoolFileRef>> {
        if self.files.is_empty() {
            return None;
        }
        let mut files = Vec::new();
        let mut size = 0;
        for file in self.files.iter().take(limit) {
            let segment = file.path.extension().is_some_and(|ext| ext == "batch");
            size += file.bytes;
            if !files.is_empty() && (segment || size > max_bytes) {
                break;
            }
            files.push(file.clone());
            if segment {
                break;
            }
        }
        Some(files)
    }

    fn next_delivery_plan(&mut self, limit: usize, max_bytes: u64) -> Option<DeliveryPlan> {
        let has_disk = !self.files.is_empty();
        let replay = std::mem::take(&mut self.replay_next) && has_disk;
        if !replay && let Some(batch) = self.pop_memory_batch(limit, max_bytes, false) {
            return Some(DeliveryPlan::Memory(batch));
        }
        self.peek_disk_files(limit, max_bytes)
            .map(DeliveryPlan::Disk)
    }

    fn begin_shutdown_drain(&mut self) {
        self.stop_background_flush = true;
        self.restore_quarantined_files();
    }

    fn enable_shutdown_backlog(&mut self) {
        self.shutdown_backlog = true;
    }

    fn has_runnable_work(&self) -> bool {
        !self.entries.is_empty() || !self.files.is_empty() || self.retry.is_some()
    }

    fn has_full_group(&self, target: usize) -> bool {
        self.entries.len() >= target.min(REQUEST_LOG_GROUP)
            || !self.files.is_empty()
            || self.retry.is_some()
    }

    fn is_admission_full(&self, buffer_limit: usize, spool_limit: u64) -> bool {
        self.slots >= buffer_limit || self.pending >= spool_limit
    }

    fn pending_counts(&self) -> (usize, usize) {
        (self.slots, self.files.len() + self.quarantined_files.len())
    }

    fn depth_bytes(&self) -> (u64, u64) {
        (self.pending, self.disk)
    }

    fn flush_schedule(&self, interval: Duration) -> Option<FlushSchedule> {
        if self.stop_background_flush {
            return None;
        }
        let log_due = if self.entries.len() >= REQUEST_LOG_GROUP
            || self.retry.is_some()
            || !self.files.is_empty()
        {
            Some(tokio::time::Instant::now())
        } else {
            self.first.map(|first| first + interval)
        };
        let has_quarantined_disk = !self.quarantined_files.is_empty();
        Some(FlushSchedule {
            log_due,
            has_held: !self.held.is_empty() || has_quarantined_disk,
            has_quarantined_disk,
        })
    }
}

impl LogQueue {
    pub(super) fn with_recovered_files(files: Vec<SpoolFileRef>) -> Self {
        Self {
            state: std::sync::Mutex::new(QueueState::from_recovered_files(files)),
            ..Default::default()
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, QueueState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn wait_for_space(&self) -> tokio::sync::futures::Notified<'_> {
        self.space.notified()
    }

    pub(super) fn publish(
        &self,
        log: Box<SpoolRequestLog>,
        bytes: u64,
        limit: usize,
        quota: u64,
        admitted: bool,
    ) -> Result<(), Box<SpoolRequestLog>> {
        let should_notify = self
            .lock()
            .enqueue_memory(log, bytes, limit, quota, admitted)?;
        if should_notify {
            self.ready.notify_one();
        }
        Ok(())
    }

    pub(super) fn reserve_fallback_spill(
        &self,
        size: u64,
        quota: u64,
    ) -> Result<(), RequestLogAdmissionError> {
        self.lock().reserve_fallback_spill(size, quota)
    }

    pub(super) fn finish_fallback_spill(
        &self,
        size: u64,
        file: Result<SpoolFileRef, String>,
    ) -> Result<(), RequestLogAdmissionError> {
        let result = self.lock().finish_fallback_spill(size, file);
        if result.is_ok() {
            self.ready.notify_one();
        } else {
            self.space.notify_waiters();
        }
        result
    }

    pub(super) fn take_memory(&self, limit: usize, include_held: bool) -> Option<Delivery<'_>> {
        let data = self
            .lock()
            .pop_memory_batch(limit, REQUEST_LOG_BATCH_BYTES, include_held)?;
        Some(Delivery {
            queue: self,
            logs: data.logs,
            source: DeliverySource::Memory(data.sizes),
        })
    }

    pub(super) fn next_delivery(&self, limit: usize) -> Option<NextDelivery<'_>> {
        match self
            .lock()
            .next_delivery_plan(limit, REQUEST_LOG_BATCH_BYTES)?
        {
            DeliveryPlan::Memory(data) => Some(NextDelivery::Memory(Delivery {
                queue: self,
                logs: data.logs,
                source: DeliverySource::Memory(data.sizes),
            })),
            DeliveryPlan::Disk(files) => Some(NextDelivery::Disk(files)),
        }
    }

    /// Re-check held memory logs while holding `flush_lock` (never nesting
    /// `LogQueue` and `ChargeQueue` locks). Ready entries return to the front.
    pub(super) fn promote_ready_held(
        &self,
        _flush_guard: &MutexGuard<'_, ()>,
        mut is_pending: impl FnMut(&SpoolRequestLog) -> bool,
    ) -> bool {
        let held = self.lock().take_held();
        if held.is_empty() {
            return false;
        }
        let mut ready = Vec::new();
        let mut still_held = VecDeque::new();
        for item in held {
            if is_pending(&item.0) {
                still_held.push_back(item);
            } else {
                ready.push(item);
            }
        }
        self.lock().restore_held_partition(ready, still_held)
    }

    pub(super) fn is_background_flush_stopped(&self) -> bool {
        self.lock().stop_background_flush
    }

    pub(super) fn requeue_quarantined_if_running(&self, _flush_guard: &MutexGuard<'_, ()>) -> bool {
        let mut q = self.lock();
        if q.stop_background_flush {
            return false;
        }
        q.restore_quarantined_files();
        true
    }

    pub(super) fn record_quarantined_spills(&self, files: Vec<SpoolFileRef>) {
        self.lock().push_quarantined_files(files);
    }

    pub(super) fn acknowledge_disk_files(&self, count: usize) {
        self.lock().complete_disk_files(count);
        self.space.notify_waiters();
    }

    pub(super) fn begin_shutdown_drain(&self, _flush_guard: &MutexGuard<'_, ()>) {
        self.lock().begin_shutdown_drain();
        self.ready.notify_one();
    }

    pub(super) fn release_shutdown_backlog(&self) {
        self.lock().enable_shutdown_backlog();
        self.space.notify_waiters();
    }

    pub(super) fn has_full_group(&self, target: usize) -> bool {
        self.lock().has_full_group(target)
    }

    pub(super) fn is_admission_full(&self, buffer_limit: usize, spool_limit: u64) -> bool {
        self.lock().is_admission_full(buffer_limit, spool_limit)
    }

    pub(super) fn pending_counts(&self) -> (usize, usize) {
        self.lock().pending_counts()
    }

    pub(super) fn depth_bytes(&self) -> (u64, u64) {
        self.lock().depth_bytes()
    }

    pub(super) fn flush_schedule(&self, interval: Duration) -> Option<FlushSchedule> {
        self.lock().flush_schedule(interval)
    }
}
