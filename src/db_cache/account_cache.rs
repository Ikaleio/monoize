use dashmap::DashMap;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

// A fixed set of locks bounds even concurrent misses for untrusted keys.
pub(super) const LOAD_STRIPES: usize = 256;

// One rotating hand per cache, independent of DashMap's shard iteration order.
// Only insert/remove paths touch it. No stale tokens accrue on invalidation.
#[derive(Debug, Default)]
pub(crate) struct EvictionClock {
    keys: std::collections::BTreeSet<String>,
    hand: String,
}

impl EvictionClock {
    pub(crate) fn admit(&mut self, key: &str, capacity: usize) -> Option<String> {
        use std::ops::Bound::{Excluded, Unbounded};
        if self.keys.contains(key) {
            return None;
        }
        let victim = if self.keys.len() >= capacity {
            let next = self
                .keys
                .range::<String, _>((Excluded(&self.hand), Unbounded))
                .next()
                .or_else(|| self.keys.first())?;
            self.hand.clone_from(next);
            self.keys.take(&self.hand)
        } else {
            None
        };
        self.keys.insert(key.to_owned());
        victim
    }

    pub(super) fn remove(&mut self, key: &str) {
        self.keys.remove(key);
    }
}

#[derive(Clone, Debug)]
pub(crate) struct LoadStripes {
    locks: Arc<[Mutex<()>; LOAD_STRIPES]>,
    hash: std::hash::RandomState,
}

impl Default for LoadStripes {
    fn default() -> Self {
        Self {
            locks: Arc::new(std::array::from_fn(|_| Mutex::new(()))),
            hash: std::hash::RandomState::new(),
        }
    }
}

impl LoadStripes {
    pub(super) fn index(&self, key: &str) -> usize {
        use std::hash::BuildHasher;
        self.hash.hash_one(key) as usize % LOAD_STRIPES
    }

    pub(crate) async fn lock_many(&self, keys: &[String]) -> Vec<tokio::sync::MutexGuard<'_, ()>> {
        let mut stripes: Vec<_> = keys.iter().map(|key| self.index(key)).collect();
        stripes.sort_unstable();
        stripes.dedup();
        let mut guards = Vec::with_capacity(stripes.len());
        for stripe in stripes {
            guards.push(self.locks[stripe].lock().await);
        }
        guards
    }

    pub(crate) async fn lock(&self, key: &str) -> tokio::sync::MutexGuard<'_, ()> {
        self.locks[self.index(key)].lock().await
    }
}

/// Invalidation and publication share a lock, but neither holds it across I/O.
/// A miss waits only for its stripe. Unrelated charges cannot starve a cold read.
#[derive(Clone, Debug)]
pub(crate) struct AccountCache<T> {
    entries: Arc<DashMap<String, (Instant, T)>>,
    epochs: Arc<[AtomicU64; LOAD_STRIPES]>,
    loads: LoadStripes,
    mutation: Arc<std::sync::Mutex<EvictionClock>>,
    ttl: Duration,
}

impl<T: Clone> AccountCache<T> {
    pub(crate) fn new(ttl: Duration) -> Self {
        Self {
            entries: Arc::default(),
            epochs: Arc::new(std::array::from_fn(|_| AtomicU64::new(0))),
            loads: LoadStripes::default(),
            mutation: Arc::default(),
            ttl,
        }
    }

    pub(crate) fn epoch(&self, key: &str) -> u64 {
        self.epochs[self.loads.index(key)].load(Ordering::Acquire)
    }

    pub(crate) fn cached(&self, key: &str, valid: &impl Fn(&T) -> bool) -> Option<T> {
        let value = self.entries.get(key)?;
        (value.0.elapsed() <= self.ttl && valid(&value.1)).then(|| value.1.clone())
    }

    pub(crate) async fn get_or_load<F, Fut>(
        &self,
        key: &str,
        valid: impl Fn(&T) -> bool,
        load: F,
    ) -> Result<Option<T>, String>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<Option<T>, String>>,
    {
        if let Some(value) = self.cached(key, &valid) {
            return Ok(Some(value));
        }
        let _load = self.loads.lock(key).await;
        if let Some(value) = self.cached(key, &valid) {
            return Ok(Some(value));
        }
        let epoch = self.epoch(key);
        let value = load().await?;
        let mut clock = self.mutation.lock().unwrap_or_else(|e| e.into_inner());
        if self.epoch(key) == epoch
            && let Some(v) = &value
            && valid(v)
        {
            self.insert_locked(&mut clock, key, Instant::now(), v.clone());
        }
        Ok(value)
    }

    fn insert_locked(&self, clock: &mut EvictionClock, key: &str, started: Instant, value: T) {
        if let Some(mut existing) = self.entries.get_mut(key) {
            *existing = (started, value);
            return;
        }
        if let Some(victim) = clock.admit(
            key,
            monoize_core::runtime_settings::current().balance_cache_capacity,
        ) {
            self.entries.remove(&victim);
        }
        self.entries.insert(key.to_owned(), (started, value));
    }

    pub(crate) fn invalidate(&self, key: &str) {
        let mut clock = self.mutation.lock().unwrap_or_else(|e| e.into_inner());
        self.epochs[self.loads.index(key)].fetch_add(1, Ordering::Release);
        clock.remove(key);
        self.entries.remove(key);
    }

    /// The epoch is sampled under the DB row lock. Commit callbacks can run
    /// out of order; never let a delayed writer overwrite a newer balance.
    pub(crate) fn committed(&self, key: &str, epoch: u64, value: T) {
        let mut clock = self.mutation.lock().unwrap_or_else(|e| e.into_inner());
        if self.epochs[self.loads.index(key)].fetch_add(1, Ordering::AcqRel) == epoch {
            self.insert_locked(&mut clock, key, Instant::now(), value);
        } else {
            clock.remove(key);
            self.entries.remove(key);
        }
    }

    pub(crate) fn invalidate_all(&self) {
        let mut clock = self.mutation.lock().unwrap_or_else(|e| e.into_inner());
        for epoch in self.epochs.iter() {
            epoch.fetch_add(1, Ordering::Release);
        }
        *clock = Default::default();
        self.entries.clear();
    }
}
