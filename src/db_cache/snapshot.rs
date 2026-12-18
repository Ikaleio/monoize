use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// SnapshotCache: whole-table snapshots for request-path reads (DPT-SC*)
// ---------------------------------------------------------------------------

/// DPT-RC1: TTL shared by the routing catalog, model-price, and group-ratio caches.
pub const REQUEST_PATH_CACHE_TTL: Duration = Duration::from_secs(60);

pub(crate) fn request_path_ttl(replica: bool) -> Duration {
    if replica {
        Duration::from_secs(1)
    } else {
        REQUEST_PATH_CACHE_TTL
    }
}

type SnapshotLoad<T> =
    futures_util::future::Shared<futures_util::future::BoxFuture<'static, Result<Arc<T>, String>>>;

struct PublishedSnapshot<T> {
    value: Arc<T>,
    loaded_at: Instant,
    generation: u64,
}

struct SnapshotInFlight<T> {
    generation: u64,
    load_id: u64,
    load: SnapshotLoad<T>,
}

struct SnapshotCacheInner<T> {
    ttl: Duration,
    generation: AtomicU64,
    next_load_id: AtomicU64,
    published: std::sync::RwLock<Option<PublishedSnapshot<T>>>,
    in_flight: std::sync::Mutex<Option<SnapshotInFlight<T>>>,
}

impl<T> SnapshotCacheInner<T> {
    fn fresh(&self) -> Option<Arc<T>> {
        let published = self.published.read().unwrap_or_else(|err| err.into_inner());
        let snapshot = published.as_ref()?;
        (snapshot.generation == self.generation.load(Ordering::Acquire)
            && snapshot.loaded_at.elapsed() <= self.ttl)
            .then(|| Arc::clone(&snapshot.value))
    }

    fn finish_load(&self, generation: u64, load_id: u64, result: &Result<Arc<T>, String>) {
        if let Ok(value) = result {
            let mut published = self
                .published
                .write()
                .unwrap_or_else(|err| err.into_inner());
            // `invalidate` increments before taking this lock, so a stale load
            // either fails this check or is dropped by the invalidation.
            if self.generation.load(Ordering::Acquire) == generation {
                *published = Some(PublishedSnapshot {
                    value: Arc::clone(value),
                    loaded_at: Instant::now(),
                    generation,
                });
            }
        }
        let mut in_flight = self.in_flight.lock().unwrap_or_else(|err| err.into_inner());
        if in_flight
            .as_ref()
            .is_some_and(|current| current.load_id == load_id)
        {
            *in_flight = None;
        }
    }
}

/// Single-flight, generation-checked snapshot of database state with a short
/// TTL. Owners MUST call `invalidate` after every committed write to the
/// underlying tables.
pub struct SnapshotCache<T> {
    inner: Arc<SnapshotCacheInner<T>>,
}

impl<T> Clone for SnapshotCache<T> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<T: Send + Sync + 'static> SnapshotCache<T> {
    pub fn new(ttl: Duration) -> Self {
        Self {
            inner: Arc::new(SnapshotCacheInner {
                ttl,
                generation: AtomicU64::new(0),
                next_load_id: AtomicU64::new(0),
                published: std::sync::RwLock::new(None),
                in_flight: std::sync::Mutex::new(None),
            }),
        }
    }

    pub async fn get_or_load<F, Fut>(&self, load: F) -> Result<Arc<T>, String>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<T, String>> + Send + 'static,
    {
        use futures_util::FutureExt;

        if let Some(value) = self.inner.fresh() {
            return Ok(value);
        }
        let shared = {
            let mut in_flight = self
                .inner
                .in_flight
                .lock()
                .unwrap_or_else(|err| err.into_inner());
            if let Some(value) = self.inner.fresh() {
                return Ok(value);
            }
            let generation = self.inner.generation.load(Ordering::Acquire);
            match in_flight.as_ref() {
                Some(current) if current.generation == generation => current.load.clone(),
                _ => {
                    let load_id = self.inner.next_load_id.fetch_add(1, Ordering::Relaxed);
                    let inner = Arc::clone(&self.inner);
                    let future = load();
                    // The cache owns the in-flight handle. Drive the load to
                    // completion even when the initiating request disconnects,
                    // so it cannot park a transaction inside a dormant future.
                    let task = tokio::spawn(async move {
                        let result = future.await.map(Arc::new);
                        inner.finish_load(generation, load_id, &result);
                        result
                    });
                    let shared = async move { task.await.map_err(|e| e.to_string())? }
                        .boxed()
                        .shared();
                    *in_flight = Some(SnapshotInFlight {
                        generation,
                        load_id,
                        load: shared.clone(),
                    });
                    shared
                }
            }
        };
        shared.await
    }

    pub fn invalidate(&self) {
        self.inner.generation.fetch_add(1, Ordering::AcqRel);
        *self
            .inner
            .published
            .write()
            .unwrap_or_else(|err| err.into_inner()) = None;
    }
}
