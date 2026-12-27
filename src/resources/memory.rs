//! Charges belong to allocations, not to the requests that reference them.
use super::Plan;
use crate::runtime_settings;
use crate::urp_spine::cache as prefixes;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

pub(crate) static RELEASED: Notify = Notify::const_new();
static USAGE: LazyLock<Mutex<Usage>> = LazyLock::new(|| {
    Mutex::new(Usage {
        plan: runtime_settings::current().resources(),
        ..Default::default()
    })
});

#[derive(Default)]
struct Usage {
    plan: Plan,
    work: usize,
    cache: usize,
    spool: usize,
    /// What the prefix pool holds. It can go at any time, so it never counts against a request.
    prefixes: usize,
    other: usize,
    rss: usize,
    group: usize,
    group_working: usize,
    last_sample: Option<Instant>,
    pressure: bool,
    low_since: Option<Instant>,
}

impl Usage {
    fn tracked(&self) -> usize {
        self.work + self.cache + self.spool + self.prefixes
    }

    fn estimated(&self) -> usize {
        self.tracked().saturating_add(self.other)
    }

    /// The memory in use that the node cannot simply drop.
    fn needed(&self) -> usize {
        self.estimated().saturating_sub(self.prefixes)
    }

    fn refresh(&mut self) {
        if self
            .last_sample
            .is_some_and(|last| last.elapsed() < Duration::from_millis(5))
        {
            return;
        }
        self.last_sample = Some(Instant::now());
        // The OS already counts resident allocations. Add only the untracked part.
        (self.group, self.group_working) = super::machine::group_usage().unwrap_or_default();
        let rss = memory_stats::memory_stats().map_or(0, |s| s.physical_mem);
        self.rss = rss;
        let shared = self.group_working.saturating_sub(rss);
        let headroom = self
            .plan
            .machine_bytes
            .unwrap_or(usize::MAX)
            .saturating_sub(shared);
        // A smaller explicit node budget inside a larger shared cgroup must not
        // charge unrelated processes to this node unless the group is filling.
        let penalty = self.plan.memory_limit_bytes.saturating_sub(headroom);
        self.other = rss.saturating_sub(self.tracked()).saturating_add(penalty);
        self.update_pressure();
    }

    fn update_pressure(&mut self) {
        let high = self.plan.memory_target_bytes;
        let low = self.plan.memory_low_bytes;
        if self.needed() >= high {
            self.pressure = true;
        }
        if self.pressure && self.needed() < low {
            if self.low_since.get_or_insert_with(Instant::now).elapsed()
                >= Duration::from_secs(self.plan.memory_recovery_secs as u64)
            {
                self.pressure = false;
                self.low_since = None;
            }
        } else {
            self.low_since = None;
        }
    }

    fn counter(&mut self, kind: Kind) -> &mut usize {
        match kind {
            Kind::Work => &mut self.work,
            Kind::Cache => &mut self.cache,
            Kind::Spool | Kind::Pinned => &mut self.spool,
        }
    }

    fn reserve(&mut self, kind: Kind, bytes: usize) -> bool {
        if bytes >= crate::payload::CHUNK {
            self.refresh();
        }
        let next = self.needed().saturating_add(bytes);
        let target = self.plan.memory_target_bytes;
        if matches!(kind, Kind::Spool) && (self.pressure || next > target) {
            return false;
        }
        if matches!(kind, Kind::Cache) && self.cache.saturating_add(bytes) > target {
            return false;
        }
        if next > self.plan.memory_limit_bytes {
            if self.spool > 0 {
                self.pressure = true;
            }
            return false;
        }
        *self.counter(kind) += bytes;
        self.update_pressure();
        true
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Kind {
    Work,
    Cache,
    Spool,
    Pinned,
}

#[derive(Debug)]
pub(crate) struct Charge {
    kind: Kind,
    bytes: usize,
}

impl Charge {
    pub(crate) fn new(kind: Kind) -> Self {
        Self { kind, bytes: 0 }
    }

    pub(crate) fn try_grow(&mut self, bytes: usize) -> bool {
        if bytes != 0 {
            let mut usage = USAGE.lock().unwrap();
            if !usage.reserve(self.kind, bytes) {
                return false;
            }
            let limit = usage.plan.memory_limit_bytes;
            shed_above(limit, usage);
        }
        self.bytes += bytes;
        true
    }

    pub(crate) fn reserve(kind: Kind, bytes: usize) -> Option<Self> {
        let mut charge = Self::new(kind);
        charge.try_grow(bytes).then_some(charge)
    }

    pub(crate) async fn acquire(bytes: usize) -> Result<Self, String> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let released = RELEASED.notified();
            tokio::pin!(released);
            released.as_mut().enable();
            if bytes > limit() {
                return Err("image operation exceeds the node memory budget".into());
            }
            if let Some(charge) = Self::reserve(Kind::Work, bytes) {
                return Ok(charge);
            }
            tokio::time::timeout_at(deadline, released)
                .await
                .map_err(|_| "timed out waiting for image memory".to_string())?;
        }
    }
}

impl Charge {
    /// Gives back what is over `bytes`.
    pub(crate) fn shrink_to(&mut self, bytes: usize) {
        if let Some(excess) = self.bytes.checked_sub(bytes) {
            self.bytes = bytes;
            *USAGE.lock().unwrap().counter(self.kind) -= excess;
            RELEASED.notify_waiters();
        }
    }
}

impl Drop for Charge {
    fn drop(&mut self) {
        if self.bytes > 0 {
            *USAGE.lock().unwrap().counter(self.kind) -= self.bytes;
            RELEASED.notify_waiters();
        }
    }
}

pub(crate) fn target() -> usize {
    USAGE.lock().unwrap().plan.memory_target_bytes
}

pub(crate) fn prefix_index_limit() -> usize {
    USAGE
        .lock()
        .unwrap()
        .plan
        .responses_ws_prefix_index_max_bytes
}

pub(crate) fn limit() -> usize {
    USAGE.lock().unwrap().plan.memory_limit_bytes
}

/// How large the prefix pool may be right now.
pub(crate) fn prefix_room() -> usize {
    let usage = USAGE.lock().unwrap();
    let free = usage
        .plan
        .memory_target_bytes
        .saturating_sub(usage.needed());
    usage.plan.prefix_cache_max_bytes.min(free)
}

/// Called with the lock of the pool, which therefore comes before the one here.
pub(crate) fn count_prefixes(bytes: usize) {
    USAGE.lock().unwrap().prefixes = bytes;
}

/// Drops prefixes that no longer fit below `ceiling`.
fn shed_above(ceiling: usize, usage: MutexGuard<'_, Usage>) {
    let excess = usage
        .estimated()
        .saturating_sub(ceiling)
        .min(usage.prefixes);
    drop(usage);
    prefixes::shed(excess);
}

pub(crate) fn cache_room() -> usize {
    let u = USAGE.lock().unwrap();
    u.plan.memory_target_bytes.saturating_sub(u.cache)
}

// The parser, normalized input and outbound request overlap briefly. Large
// attachments have their own charges, so bound the extra allowance for a turn.
pub(crate) fn admit_turn(source: &'static str, input_bytes: usize) -> Option<Charge> {
    let bytes = input_bytes
        .saturating_mul(3)
        .clamp(512 * 1024, 4 * super::MIB);
    admit_request(source, bytes)
}

pub(crate) fn admit_socket() -> Option<Charge> {
    admit_request("websocket", crate::payload::CHUNK)
}

// Check and reserve together. Multiple workers can otherwise admit an entire
// burst against the same RSS sample before any of their allocations show up.
fn admit_request(source: &'static str, bytes: usize) -> Option<Charge> {
    let mut usage = USAGE.lock().unwrap();
    usage.refresh();
    // Filling the cache up to its target must not lock out all new sessions.
    let admission = usize::midpoint(
        usage.plan.memory_target_bytes,
        usage.plan.memory_limit_bytes,
    );
    let group_full = usage.plan.machine_bytes.is_some_and(|total| {
        let burst = usage
            .plan
            .memory_limit_bytes
            .saturating_sub(usage.plan.memory_target_bytes);
        let reserve = total
            .saturating_sub(usage.plan.memory_limit_bytes)
            .min(burst);
        let used = |group: usize| group.saturating_sub(usage.prefixes);
        used(usage.group_working) >= total.saturating_sub(reserve)
            || (used(usage.group) >= total.saturating_sub(reserve / 2)
                && usage.needed() >= usage.plan.memory_target_bytes)
    });
    let bytes = bytes.min(admission / 16);
    // A sample can include allocator pages that have not yet been returned
    // while newly admitted work has not touched its pages yet. Don't assume
    // these overlap on a burst. Bound the margin to avoid counting all live
    // buffers twice on busy nodes.
    let pending = usage.work.min((admission / 2).min(128 * super::MIB));
    let resident = usage.rss.saturating_sub(usage.prefixes);
    let projected = usage.needed().max(resident.saturating_add(pending));
    let room = !group_full
        && projected.saturating_add(bytes) <= admission
        && usage.reserve(Kind::Work, bytes);
    let limit = usage.plan.memory_limit_bytes;
    shed_above(limit, usage);
    if !room {
        metrics::counter!("monoize_memory_rejections_total", "source" => source).increment(1);
    }
    room.then(|| Charge {
        kind: Kind::Work,
        bytes,
    })
}

pub(crate) fn under_pressure() -> bool {
    USAGE.lock().unwrap().pressure
}

fn sample(plan: Plan) -> bool {
    let mut usage = USAGE.lock().unwrap();
    usage.plan = plan;
    usage.refresh();
    usage.update_pressure();
    let reclaim = usage.pressure && usage.spool > 0 && usage.low_since.is_none();
    let values = [
        ("estimated", usage.estimated()),
        ("cgroup", usage.group),
        ("cgroup_working", usage.group_working),
        ("cache", usage.cache),
        ("work", usage.work),
        ("spool", usage.spool),
        ("prefixes", usage.prefixes),
        ("target", plan.memory_target_bytes),
        ("limit", plan.memory_limit_bytes),
    ];
    let pressure = usage.pressure;
    shed_above(plan.memory_target_bytes, usage);
    for (kind, value) in values {
        metrics::gauge!("monoize_memory_bytes", "kind" => kind).set(value as f64);
    }
    crate::payload::publish_disk_usage();
    prefixes::publish();
    crate::upstream_websocket::publish_history_usage();
    metrics::gauge!("monoize_memory_pressure").set(u8::from(pressure) as f64);
    RELEASED.notify_waiters();
    reclaim
}

pub(crate) fn monitor(stopped: Arc<AtomicBool>) {
    let mut updates = runtime_settings::subscribe();
    let plan = updates.borrow_and_update().resources();
    sample(plan);
    tracing::info!(?plan, "resolved node resources");
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(200));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        while !stopped.load(Ordering::Acquire) {
            tokio::select! {
                due = interval.tick() => {
                    let late = due.elapsed().as_secs_f64();
                    metrics::histogram!("monoize_runtime_schedule_lag_seconds").record(late);
                },
                _ = updates.changed() => {},
            }
            let plan = updates.borrow_and_update().resources();
            if sample(plan) {
                crate::payload::spill_cold().await;
            }
        }
    });
}
