use super::*;
use std::collections::HashSet;
use std::sync::Weak;
use std::sync::atomic::AtomicU64;

type Session = Option<crate::keyed_hash::Digest>;

#[derive(Clone)]
pub(super) struct CacheEntry {
    pub(super) lane: LaneKey,
    pub(super) public_id: String,
    pub(super) parent_id: Option<String>,
    pub(super) session: Session,
    pub(super) history: ItemHistory,
    pub(super) controls: Snapshot,
    pub(super) encrypted_include_added: bool,
    pub(super) appendable: bool,
}

impl CacheEntry {
    fn own_resident_bytes(&self) -> usize {
        size_of::<Self>()
            .saturating_add(self.public_id.capacity())
            .saturating_add(self.parent_id.as_ref().map_or(0, String::capacity))
            .saturating_add(self.lane.as_ref().map_or(0, String::capacity))
            .saturating_add(self.history.own_resident_bytes())
    }

    fn payload_ref(&self) -> Option<(usize, usize)> {
        (!self.history.payload.is_empty()).then(|| {
            (
                Arc::as_ptr(&self.history.payload) as usize,
                self.history.payload.metadata_resident_bytes(),
            )
        })
    }
}

pub(super) struct CachedRecord {
    pub(super) entry: Arc<CacheEntry>,
    parent: Option<(String, Session)>,
    own_bytes: usize,
    payload_ref: Option<(usize, usize)>,
    seq: u64,
    turn_index: u64,
    children_count: u32,
}

impl CachedRecord {
    fn new(mut entry: CacheEntry, seq: u64, turn_index: u64, children_count: u32) -> Self {
        entry.history.decoded.rest();
        let own_bytes = entry.own_resident_bytes();
        let payload_ref = entry.payload_ref();
        let parent = entry.parent_id.take().map(|id| (id, entry.session));
        Self {
            entry: Arc::new(entry),
            parent,
            own_bytes,
            payload_ref,
            seq,
            turn_index,
            children_count,
        }
    }

    // Don't keep a second, flat copy of the whole spine's pointer list per fork.
    fn snapshot_refs(&self) -> impl Iterator<Item = (usize, usize)> {
        let spine = &self.entry.history.spine;
        spine
            .unique_snapshots()
            .chain(std::iter::once(&self.entry.controls))
            .map(|snap| (snap.ptr_id(), snap.stored_bytes()))
            .chain(spine.shared_blocks())
    }

    fn exclusive_bytes(&self, ledger: &crate::payload::SharedLedger) -> usize {
        self.snapshot_refs()
            .chain(self.payload_ref)
            .filter(|&(ptr, _)| ledger.ref_count(ptr) == 1)
            .fold(self.own_bytes, |total, (_, bytes)| {
                total.saturating_add(bytes)
            })
    }
}

/// Connection-local continuation entries keyed by
/// `(session, public_id)` and per-lane `appendable` tip, with deduplicated
/// resident RAM accounting across shared `Snapshot` and `Payload` `Arc`s.
#[derive(Default)]
pub(super) struct EntryCache {
    /// Public ids are upstream ids, so two body sessions may report the same
    /// id. Each id holds at most one record per session, almost always one.
    pub(super) by_id: HashMap<String, Vec<CachedRecord>>,
    records: usize,
    turns: u64,
    lru: VecDeque<(String, u64)>,
    appendable_by_lane: HashMap<LaneKey, (String, Session)>,
    shared: crate::payload::SharedLedger,
    total_own_bytes: usize,
}

/// One clock for every connection, so global reclaim can compare recency.
static SEQ: AtomicU64 = AtomicU64::new(0);

fn next_seq() -> u64 {
    SEQ.fetch_add(1, Ordering::Relaxed) + 1
}

static REGISTRY: StdMutex<Vec<Weak<StdMutex<EntryCache>>>> = StdMutex::new(Vec::new());

/// A connection's cache, enrolled in global WS snapshot reclaim.
pub(super) fn registered() -> Arc<StdMutex<EntryCache>> {
    crate::upstream_websocket::set_ws_snapshot_reclaimer(reclaim);
    let cache = Arc::new(StdMutex::new(EntryCache::default()));
    if let Ok(mut caches) = REGISTRY.lock() {
        caches.retain(|cache| cache.strong_count() > 0);
        caches.push(Arc::downgrade(&cache));
    }
    cache
}

/// Evicts idle entries across connections until
/// `fits`. Busy caches are skipped: the caller may hold its own cache lock.
fn reclaim(fits: &dyn Fn() -> bool) {
    super::transcript::release_bookmarks(fits);
    let caches: Vec<_> = REGISTRY
        .lock()
        .map(|caches| caches.iter().filter_map(Weak::upgrade).collect())
        .unwrap_or_default();
    while !fits() {
        let oldest = caches
            .iter()
            .filter_map(|cache| Some((cache.try_lock().ok()?.idle_victim()?.1, cache)))
            .min_by_key(|(seq, _)| *seq);
        let Some((_, cache)) = oldest else {
            return;
        };
        let evicted = {
            let Ok(mut cache) = cache.try_lock() else {
                return;
            };
            let Some((id, seq)) = cache.idle_victim() else {
                return;
            };
            cache.detach(&id, |record| record.seq == seq)
        };
        // Budget charges release when the last holder drops, outside every lock.
        drop(evicted);
    }
}

impl EntryCache {
    fn connection_budget() -> usize {
        let o = crate::runtime_settings::current();
        o.responses_ws_history_max_bytes
            .saturating_mul(8)
            .min(o.responses_ws_connection_max_bytes)
            .min(o.responses_ws_shared_queue_max_bytes)
            .max(o.responses_ws_history_max_bytes)
    }

    pub(super) fn total_resident_bytes(&self) -> usize {
        self.total_own_bytes.saturating_add(self.shared.total())
    }

    fn account_add(&mut self, record: &CachedRecord) {
        self.total_own_bytes = self.total_own_bytes.saturating_add(record.own_bytes);
        for (ptr, bytes) in record.snapshot_refs().chain(record.payload_ref) {
            self.shared.add(ptr, bytes);
        }
    }

    fn account_remove(&mut self, record: &CachedRecord) {
        self.total_own_bytes = self.total_own_bytes.saturating_sub(record.own_bytes);
        for (ptr, _) in record.snapshot_refs().chain(record.payload_ref) {
            self.shared.remove(ptr);
        }
    }

    fn record(&self, public_id: &str, session: Session) -> Option<&CachedRecord> {
        self.by_id
            .get(public_id)?
            .iter()
            .find(|record| record.entry.session == session)
    }

    fn record_mut(&mut self, public_id: &str, session: Session) -> Option<&mut CachedRecord> {
        self.by_id
            .get_mut(public_id)?
            .iter_mut()
            .find(|record| record.entry.session == session)
    }

    fn unlink(
        &mut self,
        public_id: &str,
        matches: impl Fn(&CachedRecord) -> bool,
    ) -> Option<CachedRecord> {
        let records = self.by_id.get_mut(public_id)?;
        let index = records.iter().position(matches)?;
        let record = records.swap_remove(index);
        if records.is_empty() {
            self.by_id.remove(public_id);
        }
        self.records -= 1;
        self.account_remove(&record);
        let entry = &record.entry;
        if self
            .appendable_by_lane
            .get(&entry.lane)
            .is_some_and(|(id, session)| id == public_id && *session == entry.session)
        {
            self.appendable_by_lane.remove(&entry.lane);
        }
        Some(record)
    }

    fn detach(
        &mut self,
        public_id: &str,
        matches: impl Fn(&CachedRecord) -> bool,
    ) -> Option<CachedRecord> {
        let removed = self.unlink(public_id, matches)?;
        if let Some((id, session)) = &removed.parent
            && let Some(parent) = self.record_mut(id, *session)
            // An evicted parent's public id may have since been reused.
            && parent.turn_index < removed.turn_index
        {
            parent.children_count -= 1;
        }
        Some(removed)
    }

    fn touch(&mut self, public_id: &str, session: Session) {
        let seq = next_seq();
        if let Some(record) = self.record_mut(public_id, session) {
            record.seq = seq;
            self.lru.push_back((public_id.to_owned(), seq));
            self.maybe_compact_lru();
        }
    }

    fn maybe_compact_lru(&mut self) {
        let cap = self.records.saturating_mul(4).max(64);
        if self.lru.len() <= cap {
            return;
        }
        let by_id = &self.by_id;
        self.lru.retain(|(id, seq)| {
            by_id
                .get(id)
                .is_some_and(|records| records.iter().any(|record| record.seq == *seq))
        });
    }

    pub(super) fn clear_lane_appendable(&mut self, lane: &LaneKey) {
        if let Some((prev_id, session)) = self.appendable_by_lane.remove(lane)
            && let Some(record) = self.record_mut(&prev_id, session)
            && record.entry.appendable
        {
            Arc::make_mut(&mut record.entry).appendable = false;
        }
    }

    fn idle_victim(&self) -> Option<(String, u64)> {
        self.victim(None, 0, &HashSet::new(), true)
    }

    fn victim(
        &self,
        session: Option<Session>,
        protected_seq: u64,
        protected_parents: &HashSet<String>,
        byte_pressure: bool,
    ) -> Option<(String, u64)> {
        let mut oldest = None;
        let mut ancestor = None;
        let mut best = None;
        let mut best_score = 0;
        let mut age_rank = 8;
        for key @ (id, seq) in &self.lru {
            let Some(record) = self
                .by_id
                .get(id)
                .and_then(|bucket| bucket.iter().find(|r| r.seq == *seq))
            else {
                continue;
            };
            if *seq == protected_seq
                || protected_parents.contains(id)
                || session.is_some_and(|s| s != record.entry.session)
                || Arc::strong_count(&record.entry) != 1
            {
                continue;
            }
            if record.children_count > 0 {
                if byte_pressure {
                    oldest.get_or_insert(key);
                } else if self.turns - record.turn_index >= 256
                    && !record.turn_index.is_power_of_two()
                {
                    ancestor.get_or_insert(key);
                }
                continue;
            }
            if !byte_pressure {
                return Some(key.clone());
            }
            let score = record.exclusive_bytes(&self.shared).max(1024) as u128 * age_rank;
            if score > best_score {
                best_score = score;
                best = Some(key);
            }
            age_rank -= 1;
            if age_rank == 0 {
                break;
            }
        }
        if byte_pressure {
            best.or(oldest)
        } else {
            ancestor
        }
        .cloned()
    }

    /// Unified budget enforcement and LRU eviction shared by `insert` and
    /// `update_history`. Protects the committed record and active fork parents,
    /// prioritizes same-session LRU eviction before ever touching other
    /// sessions, and pushes evicted entries into `retired` for lock-free drop.
    fn enforce_budget(
        &mut self,
        max_bytes: usize,
        protected_seq: u64,
        owner_session: Session,
        protected_parents: &HashSet<String>,
        retired: &mut Vec<Arc<CacheEntry>>,
    ) {
        while self.records > 1 {
            let byte_pressure = self.total_resident_bytes() > max_bytes;
            if !byte_pressure && self.records <= MAX_CONNECTION_ENTRIES {
                break;
            }
            let pick =
                |session| self.victim(session, protected_seq, protected_parents, byte_pressure);
            let Some((id, seq)) = pick(Some(owner_session)).or_else(|| pick(None)) else {
                break;
            };
            let evicted = self
                .detach(&id, |record| record.seq == seq)
                .expect("selected entry");
            retired.push(evicted.entry);
        }
    }

    /// Single commit path for both `insert` and `update_history`: updates
    /// deduplicated resident accounting, lane appendable index, LRU order,
    /// and enforces budget/eviction while deferring all drops to `retired`.
    fn commit_entry(
        &mut self,
        mut entry: CacheEntry,
        max_bytes: usize,
        protected_parents: &HashSet<String>,
        retired: &mut Vec<Arc<CacheEntry>>,
    ) {
        let public_id = entry.public_id.clone();
        let session = entry.session;
        let appendable_lane = entry.appendable.then(|| entry.lane.clone());
        let (turn_index, children_count) =
            if let Some(old) = self.unlink(&public_id, |record| record.entry.session == session) {
                entry.parent_id = old.parent.map(|(id, _)| id);
                retired.push(old.entry);
                (old.turn_index, old.children_count)
            } else {
                if let Some(parent) = entry
                    .parent_id
                    .as_ref()
                    .and_then(|id| self.record_mut(id, session))
                {
                    parent.children_count += 1;
                } else {
                    entry.parent_id = None;
                }
                self.turns += 1;
                (self.turns, 0)
            };
        let seq = next_seq();
        let record = CachedRecord::new(entry, seq, turn_index, children_count);
        self.account_add(&record);
        self.by_id
            .entry(public_id.clone())
            .or_default()
            .push(record);
        self.records += 1;
        if let Some(lane) = appendable_lane {
            self.appendable_by_lane
                .insert(lane, (public_id.clone(), session));
        }
        self.lru.push_back((public_id, seq));
        self.enforce_budget(max_bytes, seq, session, protected_parents, retired);
        self.maybe_compact_lru();
    }

    pub(super) fn insert(
        &mut self,
        entry: CacheEntry,
        protected_parents: &HashSet<String>,
        retired: &mut Vec<Arc<CacheEntry>>,
    ) {
        self.insert_with_budget(entry, Self::connection_budget(), protected_parents, retired);
    }

    fn insert_with_budget(
        &mut self,
        entry: CacheEntry,
        max_bytes: usize,
        protected_parents: &HashSet<String>,
        retired: &mut Vec<Arc<CacheEntry>>,
    ) {
        self.clear_lane_appendable(&entry.lane);
        self.commit_entry(entry, max_bytes, protected_parents, retired);
    }

    pub(super) fn update_history(
        &mut self,
        public_id: &str,
        session: Session,
        history: ItemHistory,
        protected_parents: &HashSet<String>,
        retired: &mut Vec<Arc<CacheEntry>>,
    ) -> Option<ItemHistory> {
        self.update_history_with_budget(
            public_id,
            session,
            history,
            Self::connection_budget(),
            protected_parents,
            retired,
        )
    }

    fn update_history_with_budget(
        &mut self,
        public_id: &str,
        session: Session,
        history: ItemHistory,
        max_bytes: usize,
        protected_parents: &HashSet<String>,
        retired: &mut Vec<Arc<CacheEntry>>,
    ) -> Option<ItemHistory> {
        let Some(existing) = self.record(public_id, session) else {
            return Some(history);
        };
        let existing = &existing.entry;
        let updated = CacheEntry {
            lane: existing.lane.clone(),
            public_id: existing.public_id.clone(),
            parent_id: None,
            session,
            history,
            controls: existing.controls.clone(),
            encrypted_include_added: existing.encrypted_include_added,
            appendable: existing.appendable,
        };
        self.commit_entry(updated, max_bytes, protected_parents, retired);
        None
    }

    pub(super) fn get_for_session(
        &mut self,
        public_id: &str,
        session: Session,
    ) -> Option<Arc<CacheEntry>> {
        let matched = self.record(public_id, session)?.entry.clone();
        self.touch(public_id, session);
        Some(matched)
    }

    pub(super) fn get_appendable(&mut self, lane: &LaneKey) -> Option<Arc<CacheEntry>> {
        let (public_id, session) = self.appendable_by_lane.get(lane)?.clone();
        let entry = self
            .record(&public_id, session)
            .filter(|record| record.entry.lane == *lane && record.entry.appendable)
            .map(|record| record.entry.clone())?;
        self.touch(&public_id, session);
        Some(entry)
    }

    pub(super) fn remove_by_id(
        &mut self,
        lane: &LaneKey,
        public_id: &str,
        session: Session,
    ) -> Option<Arc<CacheEntry>> {
        self.detach(public_id, |record| {
            record.entry.lane == *lane && record.entry.session == session
        })
        .map(|record| record.entry)
    }

    /// The lane of `public_id`; a `None` session filter matches any session.
    pub(super) fn entry_lane(&self, public_id: &str, session: Option<Session>) -> Option<LaneKey> {
        self.by_id
            .get(public_id)?
            .iter()
            .find(|record| session.is_none_or(|session| record.entry.session == session))
            .map(|record| record.entry.lane.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_entry(
        lane: Option<&str>,
        public_id: &str,
        session: Option<crate::keyed_hash::Digest>,
        parts: Vec<Snapshot>,
        appendable: bool,
    ) -> CacheEntry {
        let mut spine = crate::urp_spine::ChunkedSpine::default();
        for part in parts {
            spine.seal(part, 1);
        }
        CacheEntry {
            lane: lane.map(str::to_owned),
            public_id: public_id.to_owned(),
            parent_id: None,
            session,
            history: ItemHistory {
                spine,
                items: 1,
                bytes: 128,
                ..ItemHistory::default()
            },
            controls: Snapshot::in_memory(b"{}".to_vec()),
            encrypted_include_added: false,
            appendable,
        }
    }

    #[test]
    fn update_history_evicts_over_budget_while_protecting_fork_parents_and_other_sessions() {
        let mut cache = EntryCache::default();
        let session_a = Some([1u8; 16]);
        let session_b = Some([2u8; 16]);
        let protected = HashSet::from(["parent_a".to_string()]);
        let mut retired = Vec::new();

        // Insert oldest protected fork parent, another session's entry, an
        // evictable same-session entry, and the target entry to be updated.
        let parent_snap = Snapshot::in_memory(vec![b'p'; 200]);
        let other_snap = Snapshot::in_memory(vec![b'o'; 200]);
        let old_a_snap = Snapshot::in_memory(vec![b'a'; 600]);
        let target_initial = Snapshot::in_memory(vec![b't'; 100]);

        let generous = 64 * 1024;
        cache.insert_with_budget(
            make_entry(
                Some("l1"),
                "parent_a",
                session_a,
                vec![parent_snap.clone()],
                false,
            ),
            generous,
            &protected,
            &mut retired,
        );
        cache.insert_with_budget(
            make_entry(Some("l2"), "other_b", session_b, vec![other_snap], false),
            generous,
            &protected,
            &mut retired,
        );
        cache.insert_with_budget(
            make_entry(Some("l3"), "evictable_a", session_a, vec![old_a_snap], true),
            generous,
            &protected,
            &mut retired,
        );
        cache.insert_with_budget(
            make_entry(
                Some("l4"),
                "target_a",
                session_a,
                vec![parent_snap.clone(), target_initial],
                true,
            ),
            generous,
            &protected,
            &mut retired,
        );
        assert!(retired.is_empty());

        // `parent_snap` is shared between `parent_a` and `target_a`; verify it is
        // NOT double-counted in `total_resident_bytes()`.
        let bytes_before = cache.total_resident_bytes();
        let single_sum: usize = cache
            .by_id
            .values()
            .flatten()
            .map(|r| {
                r.own_bytes
                    + r.snapshot_refs().map(|(_, b)| b).sum::<usize>()
                    + r.payload_ref.map_or(0, |(_, b)| b)
            })
            .sum();
        assert!(bytes_before < single_sum);

        // Grow `target_a` via `update_history` with a tight budget that requires
        // evicting `evictable_a`, while keeping `parent_a` (protected) and `other_b`.
        let big_steer = Snapshot::in_memory(vec![b's'; 900]);
        let mut updated_history = ItemHistory {
            items: 2,
            bytes: 1100,
            ..ItemHistory::default()
        };
        updated_history.spine.seal(parent_snap, 1);
        updated_history.spine.seal(big_steer, 1);
        updated_history.file_scopes.insert(
            "file_abc".to_owned(),
            FileScope {
                protocol: crate::urp::Protocol::Responses,
                provider_id: Some("prov_1".to_owned()),
                channel_id: Some("chan_1".to_owned()),
                credential_scope: Some("cred_1".to_owned()),
            },
        );
        let budget = bytes_before + 500;
        let unused = cache.update_history_with_budget(
            "target_a",
            session_a,
            updated_history,
            budget,
            &protected,
            &mut retired,
        );
        assert!(unused.is_none());
        assert!(cache.total_resident_bytes() <= budget);
        assert!(cache.by_id.contains_key("parent_a"));
        assert!(cache.by_id.contains_key("other_b"));
        assert!(cache.by_id.contains_key("target_a"));
        assert!(!cache.by_id.contains_key("evictable_a"));
        assert!(cache.get_appendable(&Some("l3".to_owned())).is_none());

        // Both the superseded `target_a` entry and evicted `evictable_a` are
        // returned in `retired` so callers drop them outside the cache lock.
        let retired_ids: HashSet<&str> = retired.iter().map(|e| e.public_id.as_str()).collect();
        assert!(retired_ids.contains("target_a"));
        assert!(retired_ids.contains("evictable_a"));
        assert_eq!(retired.len(), 2);
    }
}
