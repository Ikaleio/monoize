//! What the next turn of a conversation can reuse, in one pool for the whole node.
//!
//! Nothing here owns history. An entry only saves work, so the pool gives its memory back before a
//! request has to wait, spill to disk or fail.

use crate::keyed_hash::{Digest, digest_bytes};
use crate::resources::memory;
use std::any::Any;
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// A conversation that rested this long gives way to the others.
pub(crate) const RESTING: Duration = Duration::from_secs(5 * 60);

static POOL: LazyLock<Mutex<Pool>> = LazyLock::new(Mutex::default);

type Value = Arc<dyn Any + Send + Sync>;

struct Entry {
    key: Digest,
    value: Value,
    bytes: usize,
    used: Instant,
}

#[derive(Default)]
struct Pool {
    entries: Vec<Entry>,
    places: HashMap<Digest, usize>,
    by_use: BTreeSet<(Instant, Digest)>,
    bytes: usize,
    /// Seeds the choice of a random entry, which the keyed hash makes unpredictable.
    draws: u64,
}

impl Pool {
    fn lock() -> MutexGuard<'static, Self> {
        POOL.lock().unwrap()
    }

    fn insert(&mut self, entry: Entry) {
        self.bytes += entry.bytes;
        self.by_use.insert((entry.used, entry.key));
        self.places.insert(entry.key, self.entries.len());
        self.entries.push(entry);
    }

    fn remove(&mut self, place: usize) -> Entry {
        let entry = self.entries.swap_remove(place);
        self.places.remove(&entry.key);
        self.by_use.remove(&(entry.used, entry.key));
        self.bytes -= entry.bytes;
        if let Some(moved) = self.entries.get(place) {
            self.places.insert(moved.key, place);
        }
        entry
    }

    /// Takes out entries until the others fit in `room`. The caller drops them without the lock,
    /// because a long conversation takes a while to free.
    fn shrink(&mut self, room: usize) -> Vec<Entry> {
        let now = Instant::now();
        let mut retired = Vec::new();
        while self.bytes > room {
            let Some((used, key)) = self.by_use.first() else {
                break;
            };
            // Agents return in turn. If they do not all fit, the one that waited longest is the
            // next to return, so taking the oldest entry would never leave a hit.
            let place = if now.saturating_duration_since(*used) > RESTING {
                self.places[key]
            } else {
                self.draws += 1;
                let random = u128::from_le_bytes(digest_bytes(&self.draws.to_le_bytes()));
                (random % self.entries.len() as u128) as usize
            };
            retired.push(self.remove(place));
        }
        retired
    }
}

/// The entry of a conversation. The caller still has to check how much of it fits the request.
pub(crate) fn lookup<T: Any + Send + Sync>(key: &Digest) -> Option<Arc<T>> {
    let mut pool = Pool::lock();
    let place = *pool.places.get(key)?;
    let now = Instant::now();
    let entry = &mut pool.entries[place];
    let value = entry.value.clone();
    let used = std::mem::replace(&mut entry.used, now);
    pool.by_use.remove(&(used, *key));
    pool.by_use.insert((now, *key));
    drop(pool);
    value.downcast().ok()
}

/// Replaces the entry of a conversation, and makes room for it if the pool is full.
pub(crate) fn store<T: Any + Send + Sync>(key: Digest, value: Arc<T>, bytes: usize) {
    let bytes = bytes + size_of::<Entry>() + 3 * size_of::<Digest>();
    let room = memory::prefix_room();
    if bytes > room {
        return;
    }
    let mut pool = Pool::lock();
    let place = pool.places.get(&key).copied();
    let replaced = place.map(|place| pool.remove(place));
    let retired = pool.shrink(room - bytes);
    pool.insert(Entry {
        key,
        value,
        bytes,
        used: Instant::now(),
    });
    memory::count_prefixes(pool.bytes);
    drop(pool);
    drop(replaced);
    evicted("capacity", retired);
}

/// Gives up at least `bytes`, or everything.
pub(crate) fn shed(bytes: usize) {
    if bytes == 0 {
        return;
    }
    let mut pool = Pool::lock();
    let room = pool.bytes.saturating_sub(bytes);
    let retired = pool.shrink(room);
    memory::count_prefixes(pool.bytes);
    drop(pool);
    evicted("memory", retired);
}

/// Gives up entries that hold a `T`, those first that rested longest, until `fits`.
pub(crate) fn release<T: Any>(fits: &dyn Fn() -> bool) {
    const BATCH: usize = 32;
    while !fits() {
        let mut pool = Pool::lock();
        let places = pool.by_use.iter().map(|(_, key)| (key, pool.places[key]));
        let held = places.filter(|(_, place)| pool.entries[*place].value.is::<T>());
        let keys: Vec<Digest> = held.map(|(key, _)| *key).take(BATCH).collect();
        let retired: Vec<_> = keys
            .iter()
            .map(|key| {
                let place = pool.places[key];
                pool.remove(place)
            })
            .collect();
        memory::count_prefixes(pool.bytes);
        drop(pool);
        if retired.is_empty() {
            return;
        }
        evicted("memory", retired);
    }
}

fn evicted(reason: &'static str, retired: Vec<Entry>) {
    if !retired.is_empty() {
        metrics::counter!("monoize_prefix_cache_evictions_total", "reason" => reason)
            .increment(retired.len() as u64);
    }
}

/// Counts whether a request that qualifies for reuse found anything to reuse.
pub(crate) fn record(cache: &'static str, hit: bool) {
    let result = if hit { "hit" } else { "miss" };
    metrics::counter!("monoize_prefix_cache_total", "cache" => cache, "result" => result)
        .increment(1);
}

pub(crate) fn publish() {
    let entries = Pool::lock().entries.len();
    metrics::gauge!("monoize_prefix_cache_entries").set(entries as f64);
}
