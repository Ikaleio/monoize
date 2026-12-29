use super::account_cache::{EvictionClock, LOAD_STRIPES, LoadStripes};
use crate::users::{ApiKey, User};
use dashmap::DashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// ApiKeyCache: caches validated API key lookups, invalidated on mutation
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct AuthMutation {
    epochs: [Option<Instant>; LOAD_STRIPES],
    clock: EvictionClock,
    key_id_index: std::collections::HashMap<String, std::collections::HashSet<String>>,
    user_id_index: std::collections::HashMap<String, std::collections::HashSet<String>>,
}

#[derive(Clone)]
struct CachedApiKeyEntry {
    transform_revision: u64,
    api_key: ApiKey,
    user: User,
    cached_at: Instant,
}

/// Caches successful `validate_api_key` results keyed by the complete API key.
/// Entries expire after `ttl`. Mutations to api_keys table must call `invalidate_*`.
#[derive(Debug, Clone)]
pub struct ApiKeyCache {
    pub(crate) loads: LoadStripes,
    cache: Arc<DashMap<String, CachedApiKeyEntry>>,
    ttl: Duration,
    capacity: Option<usize>,
    mutation_lock: Arc<std::sync::Mutex<AuthMutation>>,
}

impl std::fmt::Debug for CachedApiKeyEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CachedApiKeyEntry")
            .field("api_key_id", &self.api_key.id)
            .field("user_id", &self.user.id)
            .finish()
    }
}

impl ApiKeyCache {
    pub fn new(ttl: Duration) -> Self {
        Self {
            capacity: None,
            ..Self::with_capacity(ttl, 1)
        }
    }

    pub fn with_capacity(ttl: Duration, capacity: usize) -> Self {
        Self {
            loads: LoadStripes::default(),
            cache: Arc::new(DashMap::new()),
            ttl,
            capacity: Some(capacity.max(1)),
            mutation_lock: Arc::new(std::sync::Mutex::new(AuthMutation {
                epochs: [None; LOAD_STRIPES],
                clock: Default::default(),
                key_id_index: Default::default(),
                user_id_index: Default::default(),
            })),
        }
    }

    fn lock_mutation(&self) -> std::sync::MutexGuard<'_, AuthMutation> {
        self.mutation_lock
            .lock()
            .unwrap_or_else(|err| err.into_inner())
    }

    pub(crate) fn get(&self, key: &str, transform_revision: u64) -> Option<(ApiKey, User)> {
        let entry = self.cache.get(key)?;
        if entry.transform_revision != transform_revision {
            return None;
        }
        if entry.cached_at.elapsed() > self.ttl {
            drop(entry);
            let mut guard = self.lock_mutation();
            if self
                .cache
                .get(key)
                .is_some_and(|entry| entry.cached_at.elapsed() > self.ttl)
            {
                self.remove_key_locked(&mut guard, key);
            }
            return None;
        }
        Some((entry.api_key.clone(), entry.user.clone()))
    }

    pub(crate) fn insert_if_current(
        &self,
        key: String,
        started: Instant,
        transform_revision: u64,
        api_key: ApiKey,
        user: User,
    ) -> bool {
        let mut guard = self.lock_mutation();
        // On a cold miss we only learn the key ID and owner after the read.
        // Compare all three stripes so eviction cannot hide an ACL change.
        if [&key, &api_key.id, &api_key.user_id]
            .iter()
            .any(|id| guard.epochs[self.loads.index(id)].is_some_and(|at| at >= started))
        {
            return false;
        }
        if self.cache.contains_key(&key) {
            self.remove_key_locked(&mut guard, &key);
        }
        let capacity = self
            .capacity
            .unwrap_or_else(|| monoize_core::runtime_settings::current().api_key_cache_capacity);
        if let Some(victim) = guard.clock.admit(&key, capacity) {
            self.remove_key_locked(&mut guard, &victim);
        }
        let cache_key = key.clone();
        let api_key_id = api_key.id.clone();
        let user_id = api_key.user_id.clone();
        self.cache.insert(
            key,
            CachedApiKeyEntry {
                transform_revision,
                api_key,
                user,
                cached_at: Instant::now(),
            },
        );
        guard
            .key_id_index
            .entry(api_key_id)
            .or_default()
            .insert(cache_key.clone());
        guard
            .user_id_index
            .entry(user_id)
            .or_default()
            .insert(cache_key);
        true
    }

    pub fn invalidate_by_key_id(&self, key_id: &str) {
        let mut guard = self.lock_mutation();
        self.invalidate_key_id_locked(&mut guard, key_id);
    }

    /// Invalidate all keys belonging to a user.
    pub fn invalidate_by_user_id(&self, user_id: &str) {
        let mut guard = self.lock_mutation();
        guard.epochs[self.loads.index(user_id)] = Some(Instant::now());
        if let Some(keys) = guard.user_id_index.remove(user_id) {
            for key in keys {
                self.remove_key_locked(&mut guard, &key);
            }
        }
    }

    /// Invalidate entries matching any of the given key IDs.
    pub fn invalidate_by_key_ids(&self, key_ids: &[String]) {
        let mut guard = self.lock_mutation();
        for key_id in key_ids {
            self.invalidate_key_id_locked(&mut guard, key_id);
        }
    }

    pub fn invalidate(&self, key: &str) {
        let mut guard = self.lock_mutation();
        guard.epochs[self.loads.index(key)] = Some(Instant::now());
        self.remove_key_locked(&mut guard, key);
    }

    /// Remove all entries.
    pub fn invalidate_all(&self) {
        let mut guard = self.lock_mutation();
        guard.epochs.fill(Some(Instant::now()));
        guard.clock = Default::default();
        guard.key_id_index.clear();
        guard.user_id_index.clear();
        self.cache.clear();
    }

    pub fn spawn_eviction_task(self, interval: Duration) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(interval);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                ticker.tick().await;
                let expired = self
                    .cache
                    .iter()
                    .filter(|entry| entry.cached_at.elapsed() > self.ttl)
                    .map(|entry| entry.key().clone())
                    .collect::<Vec<_>>();
                let mut guard = self.lock_mutation();
                for key in expired {
                    if self
                        .cache
                        .get(&key)
                        .is_some_and(|entry| entry.cached_at.elapsed() > self.ttl)
                    {
                        self.remove_key_locked(&mut guard, &key);
                    }
                }
            }
        })
    }

    fn invalidate_key_id_locked(&self, guard: &mut AuthMutation, key_id: &str) {
        guard.epochs[self.loads.index(key_id)] = Some(Instant::now());
        if let Some(keys) = guard.key_id_index.remove(key_id) {
            for key in keys {
                self.remove_key_locked(guard, &key);
            }
        }
    }

    fn remove_key_locked(&self, guard: &mut AuthMutation, key: &str) {
        guard.clock.remove(key);
        let Some((_, entry)) = self.cache.remove(key) else {
            return;
        };
        remove_index_entry(&mut guard.key_id_index, &entry.api_key.id, key);
        remove_index_entry(&mut guard.user_id_index, &entry.api_key.user_id, key);
    }
}

fn remove_index_entry(
    index: &mut std::collections::HashMap<String, std::collections::HashSet<String>>,
    index_key: &str,
    cache_key: &str,
) {
    if let Some(members) = index.get_mut(index_key) {
        members.remove(cache_key);
        if members.is_empty() {
            index.remove(index_key);
        }
    }
}
