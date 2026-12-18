use super::super::*;
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, oneshot, watch};

pub(super) const MAX_PENDING: u32 = 32_768;
pub(super) const SQLITE_BATCH: usize = 64;
// PG UNNEST has a fixed parameter count regardless of batch size; a larger cap
// lets a single WAL sync clear bursts after a PG checkpoint instead of stacking
// serial round trips while commit-gated callers wait.
pub(super) const POSTGRES_BATCH: usize = 512;
pub(super) const POSTGRES_FLUSH_AT: usize = 64;
pub(super) const POSTGRES_SINGLETON: Duration = Duration::from_millis(3);
pub(super) const POSTGRES_BUSY: Duration = Duration::from_millis(6);

pub(super) type Outcome = Result<PlanChargeAllocation, BillingError>;

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct Charge {
    pub(super) id: String,
    pub(super) sub_account: Option<String>,
    pub(super) amount: i128,
    pub(super) meta: Value,
    // A fixed allocation is priced at handoff, not at the (possibly much
    // later) replay time. A restored record has no in-process reservation.
    #[serde(default)]
    pub(super) fixed: bool,
    #[serde(skip)]
    pub(super) reserved: bool,
    #[serde(skip, default = "Instant::now")]
    pub(super) started: Instant,
}

pub(super) struct Ticket {
    pub(super) complete: oneshot::Sender<Outcome>,
    pub(super) fence: Option<Settlement>,
    pub(super) _slot: OwnedSemaphorePermit,
}

impl Ticket {
    pub(super) fn finish(self, outcome: Outcome) {
        drop(self.fence);
        let _ = self.complete.send(outcome);
    }
}

#[derive(Default)]
pub(super) struct PendingDebits {
    pub(super) main: i128,
    pub(super) keys: HashMap<String, (i128, u64)>,
}

impl PendingDebits {
    pub(super) fn amount(&self, key: Option<&str>) -> i128 {
        match key {
            Some(id) => self.keys.get(id).map_or(0, |v| v.0),
            None => self.main,
        }
    }

    pub(super) fn reserve(&mut self, job: &Charge, balance: i128, epoch: u64) -> bool {
        let key = job.sub_account.as_deref();
        let Some(total) = self.amount(key).checked_add(job.amount) else {
            return false;
        };
        if balance.checked_sub(total).is_none() {
            return false;
        }
        if let Some(id) = key {
            let entry = self.keys.entry(id.to_owned()).or_insert((0, epoch));
            if entry.1 != epoch {
                return false;
            }
            entry.0 = total;
        } else {
            self.main = total;
        }
        true
    }

    pub(super) fn release(&mut self, jobs: &[Charge]) {
        for job in jobs.iter().filter(|job| job.reserved) {
            if let Some(id) = job.sub_account.as_deref() {
                let debit = self.keys.get_mut(id).expect("reserved key debit");
                debit.0 -= job.amount;
                if debit.0 == 0 {
                    self.keys.remove(id);
                }
            } else {
                self.main -= job.amount;
            }
        }
    }

    pub(super) fn advance_key(&mut self, id: &str, epoch: u64) {
        if let Some((_, generation)) = self.keys.get_mut(id)
            && *generation == epoch
        {
            *generation = epoch.wrapping_add(1);
        }
    }
}

/// Debits of journaled charges that have not replayed. Balance reads subtract
/// them, so a database outage holds back spend instead of locking the owner out.
#[derive(Default)]
pub(super) struct JournaledDebits {
    pub(super) files: usize,
    main: i128,
    keys: HashMap<String, i128>,
}

impl JournaledDebits {
    fn amount(&self, key: Option<&str>) -> i128 {
        match key {
            Some(id) => self.keys.get(id).copied().unwrap_or(0),
            None => self.main,
        }
    }

    fn apply(&mut self, jobs: &[Charge], add: bool) {
        for job in jobs {
            let amount = if add { job.amount } else { -job.amount };
            match job.sub_account.as_deref() {
                Some(id) => {
                    let debit = self.keys.entry(id.to_owned()).or_default();
                    *debit = debit.saturating_add(amount);
                    if *debit == 0 {
                        self.keys.remove(id);
                    }
                }
                None => self.main = self.main.saturating_add(amount),
            }
        }
    }
}

#[derive(Default)]
pub(super) struct PendingAccount {
    pub(super) queue: VecDeque<(Charge, Ticket)>,
    pub(super) committing: Vec<String>,
    pub(super) pending_debits: PendingDebits,
    pub(super) flush_requested: bool,
    pub(super) wake: Option<oneshot::Sender<()>>,
}

impl PendingAccount {
    pub(super) fn flush_now(&mut self) {
        self.flush_requested = true;
        if let Some(wake) = self.wake.take() {
            let _ = wake.send(());
        }
    }
}

#[derive(Default)]
pub(super) struct Fence {
    pub(super) next: u64,
    pub(super) live: BTreeSet<u64>,
    pub(super) requests: HashMap<String, u64>,
    pub(super) waiters: VecDeque<(u64, watch::Sender<()>)>,
}

// A one-shot fence spans the gap between downstream EOF and actual billing.
// A waiter snapshots the high-water mark; subsequent turns cannot starve it.
pub(super) struct Settlement {
    pub(super) owner: Arc<ChargeQueue>,
    pub(super) user: String,
    pub(super) request: Option<String>,
    pub(super) sequence: u64,
}

impl Drop for Settlement {
    fn drop(&mut self) {
        let mut fences = self.owner.fences();
        let Some(fence) = fences.get_mut(&self.user) else {
            return;
        };
        if let Some(id) = self.request.as_ref() {
            if fence.requests.get(id) != Some(&self.sequence) {
                return;
            }
            fence.requests.remove(id);
        }
        fence.live.remove(&self.sequence);
        let Some(&oldest) = fence.live.first() else {
            fences.remove(&self.user);
            return;
        };
        // Drop only the cohorts whose snapshot has completed, rather than
        // waking every waiter on every charge in a large commit.
        while fence
            .waiters
            .front()
            .is_some_and(|(through, _)| *through <= oldest)
        {
            fence.waiters.pop_front();
        }
    }
}

pub(in crate::users) struct ChargeQueue {
    pending: Mutex<HashMap<String, PendingAccount>>,
    pub(super) recovery: tokio::sync::RwLock<()>,
    pub(super) force_journal: tokio_util::sync::CancellationToken,
    fences: Mutex<HashMap<String, Fence>>,
    pub(super) slots: Arc<Semaphore>,
    pub(super) transactions: Semaphore,
    pub(super) committed: Arc<Notify>,
    pub(super) journaled: dashmap::DashMap<String, JournaledDebits>,
    pub(super) deferred: dashmap::DashSet<String>,
    pub(super) quarantined: dashmap::DashSet<std::path::PathBuf>,
    pub(super) replay: Notify,
    sequence: std::sync::atomic::AtomicU64,
}

impl crate::db_cache::SettlementBarrier for ChargeQueue {
    fn is_pending(&self, user: &str, settlement: &str) -> bool {
        {
            let mut pending = self.pending();
            if let Some(account) = pending.get_mut(user) {
                if account.queue.iter().any(|(job, _)| job.id == settlement) {
                    account.flush_now();
                    return true;
                }
                if account.committing.iter().any(|key| key == settlement) {
                    return true;
                }
            }
        }
        // An interrupted terminal cannot race a retryable journal replay:
        // the replay's UPDATE could otherwise run just before the log INSERT.
        self.deferred.contains(settlement)
    }

    fn notify(&self) -> Arc<Notify> {
        self.committed.clone()
    }
}

impl ChargeQueue {
    pub(in crate::users) fn new(concurrency: usize) -> Self {
        Self {
            recovery: Default::default(),
            force_journal: Default::default(),
            pending: Default::default(),
            fences: Default::default(),
            slots: Arc::new(Semaphore::new(MAX_PENDING as usize)),
            transactions: Semaphore::new(concurrency),
            committed: Arc::new(Notify::new()),
            journaled: Default::default(),
            deferred: Default::default(),
            quarantined: Default::default(),
            replay: Notify::new(),
            sequence: Default::default(),
        }
    }

    pub(super) fn pending(&self) -> std::sync::MutexGuard<'_, HashMap<String, PendingAccount>> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn fences(&self) -> std::sync::MutexGuard<'_, HashMap<String, Fence>> {
        self.fences.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn begin(self: &Arc<Self>, user: &str, request: Option<&str>) -> Settlement {
        let mut fences = self.fences();
        let fence = fences.entry(user.to_owned()).or_default();
        let sequence = self
            .sequence
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        fence.next = sequence + 1;
        fence.live.insert(sequence);
        if let Some(id) = request {
            fence.requests.insert(id.to_owned(), sequence);
        }
        Settlement {
            owner: self.clone(),
            user: user.to_owned(),
            request: request.map(str::to_owned),
            sequence,
        }
    }

    pub(in crate::users::store) fn pending_counts(&self) -> (usize, usize) {
        // The shutdown barrier itself acquires every permit; count actual jobs.
        let outstanding = self
            .pending()
            .values()
            .map(|account| account.queue.len() + account.committing.len())
            .sum();
        (
            outstanding,
            self.journaled.iter().map(|entry| entry.files).sum(),
        )
    }

    pub(super) fn journal(&self, user: &str, jobs: &[Charge]) {
        let mut entry = self.journaled.entry(user.to_owned()).or_default();
        entry.files += 1;
        entry.apply(jobs, true);
    }

    /// Ends one journal file's hold on `user`, after replay or quarantine.
    pub(super) fn unjournal(&self, user: &str, jobs: &[Charge]) {
        self.journaled.remove_if_mut(user, |_, entry| {
            entry.files -= 1;
            entry.apply(jobs, false);
            entry.files == 0
        });
    }

    pub(super) fn journaled_amount(&self, user: &str, key: Option<&str>) -> i128 {
        self.journaled
            .get(user)
            .map_or(0, |entry| entry.amount(key))
    }

    pub(in crate::users::store) fn expedite(&self) {
        self.force_journal.cancel();
        self.flush_now();
    }

    fn flush_now(&self) {
        for account in self.pending().values_mut() {
            account.flush_now();
        }
    }

    pub(in crate::users) async fn drain(&self) {
        self.flush_now();
        let _all = self
            .slots
            .acquire_many(MAX_PENDING)
            .await
            .expect("charge queue is open");
    }

    pub(in crate::users::store) async fn stop_recovery(&self) {
        // Join any running replay. New replay attempts stop at the same lock.
        self.force_journal.cancel();
        let _recovery = self.recovery.write().await;
    }

    // Register under the enqueue lock so a synchronous charge or a barrier
    // cannot miss the timer. Neither the lock nor a writer permit spans a wait.
    pub(super) async fn coalesce_postgres(&self, user: &str) {
        let (oldest, singleton, mut wake) = {
            let mut pending = self.pending();
            let account = pending.get_mut(user).expect("active charge queue");
            let queue = &account.queue;
            if account.flush_requested
                || queue.len() >= POSTGRES_FLUSH_AT
                || queue.iter().any(|(job, _)| !job.fixed)
            {
                return;
            }
            let oldest = queue.front().expect("nonempty queue").0.started;
            let singleton = queue.len() == 1;
            if oldest.elapsed()
                >= if singleton {
                    POSTGRES_SINGLETON
                } else {
                    POSTGRES_BUSY
                }
            {
                return;
            }
            let (send, wake) = oneshot::channel();
            account.wake = Some(send);
            (oldest, singleton, wake)
        };
        // Only a busy owner gets the longer window. Both deadlines include
        // time spent behind the preceding commit; arrivals never restart them.
        if singleton {
            if tokio::time::timeout_at((oldest + POSTGRES_SINGLETON).into(), &mut wake)
                .await
                .is_ok()
            {
                return;
            }
            if self.pending()[user].queue.len() == 1 {
                return;
            }
        }
        let _ = tokio::time::timeout_at((oldest + POSTGRES_BUSY).into(), wake).await;
    }

    pub(in crate::users) async fn wait_for_settlement(&self, user: &str, id: &str) {
        loop {
            let committed = self.committed.notified();
            let waiting = self.pending().get_mut(user).is_some_and(|account| {
                if account.queue.iter().any(|(job, _)| job.id == id) {
                    account.flush_now();
                    return true;
                }
                account.committing.iter().any(|key| key == id)
            });
            if !waiting {
                break;
            }
            committed.await;
        }
    }
}
