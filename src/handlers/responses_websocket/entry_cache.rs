use super::*;
use std::collections::HashSet;

#[derive(Clone)]
pub(super) struct CacheEntry {
    pub(super) lane: LaneKey,
    pub(super) public_id: String,
    pub(super) session: Option<[u8; 32]>,
    pub(super) history: Transcript,
    pub(super) controls: Snapshot,
    pub(super) strip_encrypted: bool,
    pub(super) appendable: bool,
}

impl CacheEntry {
    fn own_resident_bytes(&self) -> usize {
        size_of::<Self>()
            .saturating_add(self.public_id.capacity())
            .saturating_add(self.lane.as_ref().map_or(0, String::capacity))
            .saturating_add(self.history.own_resident_bytes())
    }

    fn unique_snapshots(&self) -> Vec<(usize, usize)> {
        let mut refs = Vec::with_capacity(self.history.parts.len() + 1);
        for snap in self
            .history
            .parts
            .iter()
            .chain(std::iter::once(&self.controls))
        {
            let ptr = snap.ptr_id();
            if !refs.iter().any(|&(existing, _)| existing == ptr) {
                refs.push((ptr, snap.stored_bytes()));
            }
        }
        refs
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
    own_bytes: usize,
    snapshot_refs: Vec<(usize, usize)>,
    payload_ref: Option<(usize, usize)>,
    seq: u64,
}

impl CachedRecord {
    fn new(entry: Arc<CacheEntry>, seq: u64) -> Self {
        let own_bytes = entry.own_resident_bytes();
        let snapshot_refs = entry.unique_snapshots();
        let payload_ref = entry.payload_ref();
        Self {
            entry,
            own_bytes,
            snapshot_refs,
            payload_ref,
            seq,
        }
    }
}

/// O(1) LRU cache of connection-local continuation entries indexed by
/// `public_id` and per-lane `appendable` tip, with deduplicated resident RAM
/// accounting across shared `Snapshot` and `Payload` `Arc`s.
#[derive(Default)]
pub(super) struct EntryCache {
    pub(super) by_id: HashMap<String, CachedRecord>,
    lru: VecDeque<(String, u64)>,
    appendable_by_lane: HashMap<LaneKey, String>,
    shared_snapshots: HashMap<usize, (usize, usize)>,
    shared_payloads: HashMap<usize, (usize, usize)>,
    total_own_bytes: usize,
    total_shared_bytes: usize,
    next_seq: u64,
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
        self.total_own_bytes.saturating_add(self.total_shared_bytes)
    }

    fn account_shared_add(
        map: &mut HashMap<usize, (usize, usize)>,
        total_shared_bytes: &mut usize,
        ptr: usize,
        bytes: usize,
    ) {
        let slot = map.entry(ptr).or_insert((0, bytes));
        if slot.0 == 0 {
            *total_shared_bytes = total_shared_bytes.saturating_add(slot.1);
        }
        slot.0 += 1;
    }

    fn account_shared_remove(
        map: &mut HashMap<usize, (usize, usize)>,
        total_shared_bytes: &mut usize,
        ptr: usize,
    ) {
        if let Some(slot) = map.get_mut(&ptr) {
            slot.0 = slot.0.saturating_sub(1);
            if slot.0 == 0 {
                let bytes = slot.1;
                map.remove(&ptr);
                *total_shared_bytes = total_shared_bytes.saturating_sub(bytes);
            }
        }
    }

    fn account_add(&mut self, record: &CachedRecord) {
        self.total_own_bytes = self.total_own_bytes.saturating_add(record.own_bytes);
        for &(ptr, bytes) in &record.snapshot_refs {
            Self::account_shared_add(
                &mut self.shared_snapshots,
                &mut self.total_shared_bytes,
                ptr,
                bytes,
            );
        }
        if let Some((ptr, bytes)) = record.payload_ref {
            Self::account_shared_add(
                &mut self.shared_payloads,
                &mut self.total_shared_bytes,
                ptr,
                bytes,
            );
        }
    }

    fn account_remove(&mut self, record: &CachedRecord) {
        self.total_own_bytes = self.total_own_bytes.saturating_sub(record.own_bytes);
        for &(ptr, _) in &record.snapshot_refs {
            Self::account_shared_remove(
                &mut self.shared_snapshots,
                &mut self.total_shared_bytes,
                ptr,
            );
        }
        if let Some((ptr, _)) = record.payload_ref {
            Self::account_shared_remove(
                &mut self.shared_payloads,
                &mut self.total_shared_bytes,
                ptr,
            );
        }
    }

    fn touch(&mut self, public_id: &str) {
        if let Some(record) = self.by_id.get_mut(public_id) {
            self.next_seq = self.next_seq.wrapping_add(1);
            let seq = self.next_seq;
            record.seq = seq;
            self.lru.push_back((public_id.to_owned(), seq));
            self.maybe_compact_lru();
        }
    }

    fn maybe_compact_lru(&mut self) {
        let cap = self.by_id.len().saturating_mul(4).max(64);
        if self.lru.len() <= cap {
            return;
        }
        self.lru
            .retain(|(id, seq)| self.by_id.get(id).is_some_and(|record| record.seq == *seq));
    }

    pub(super) fn clear_lane_appendable(&mut self, lane: &LaneKey) {
        if let Some(prev_id) = self.appendable_by_lane.remove(lane)
            && let Some(record) = self.by_id.get_mut(&prev_id)
            && record.entry.appendable
        {
            Arc::make_mut(&mut record.entry).appendable = false;
        }
    }

    fn is_over_budget(&self, max_bytes: usize) -> bool {
        self.by_id.len() > 1
            && (self.by_id.len() > MAX_CONNECTION_ENTRIES
                || self.total_resident_bytes() > max_bytes)
    }

    fn remove_evicted(&mut self, evict_id: &str, retired: &mut Vec<Arc<CacheEntry>>) {
        if let Some(evicted) = self.by_id.remove(evict_id) {
            self.account_remove(&evicted);
            if self
                .appendable_by_lane
                .get(&evicted.entry.lane)
                .is_some_and(|id| id == evict_id)
            {
                self.appendable_by_lane.remove(&evicted.entry.lane);
            }
            retired.push(evicted.entry);
        }
    }

    /// Unified budget enforcement and LRU eviction shared by `insert` and
    /// `update_history`. Protects `protected_id` and active fork parents,
    /// prioritizes same-session LRU eviction before ever touching other
    /// sessions, and pushes evicted entries into `retired` for lock-free drop.
    fn enforce_budget(
        &mut self,
        max_bytes: usize,
        protected_id: &str,
        owner_session: Option<[u8; 32]>,
        protected_parents: &HashSet<String>,
        retired: &mut Vec<Arc<CacheEntry>>,
    ) {
        if !self.is_over_budget(max_bytes) {
            return;
        }
        let mut skipped: Vec<(String, u64, bool)> = Vec::new();
        while self.is_over_budget(max_bytes) {
            let Some((evict_id, evict_seq)) = self.lru.pop_front() else {
                break;
            };
            let Some(record) = self.by_id.get(&evict_id) else {
                continue;
            };
            if record.seq != evict_seq {
                continue;
            }
            if evict_id == protected_id || protected_parents.contains(&evict_id) {
                skipped.push((evict_id, evict_seq, true));
                continue;
            }
            if record.entry.session != owner_session {
                skipped.push((evict_id, evict_seq, false));
                continue;
            }
            self.remove_evicted(&evict_id, retired);
        }
        // Only touch other sessions when same-session evictions cannot bring
        // the connection back within budget; active fork parents stay pinned.
        let mut remaining: Vec<(String, u64)> = Vec::with_capacity(skipped.len());
        for (evict_id, evict_seq, is_protected) in skipped {
            if !is_protected && self.is_over_budget(max_bytes) {
                self.remove_evicted(&evict_id, retired);
            } else {
                remaining.push((evict_id, evict_seq));
            }
        }
        for item in remaining.into_iter().rev() {
            self.lru.push_front(item);
        }
    }

    /// Single commit path for both `insert` and `update_history`: updates
    /// deduplicated resident accounting, lane appendable index, LRU order,
    /// and enforces budget/eviction while deferring all drops to `retired`.
    fn commit_entry(
        &mut self,
        entry: CacheEntry,
        max_bytes: usize,
        protected_parents: &HashSet<String>,
        retired: &mut Vec<Arc<CacheEntry>>,
    ) {
        let public_id = entry.public_id.clone();
        let lane = entry.lane.clone();
        let session = entry.session;
        let appendable = entry.appendable;
        if let Some(old) = self.by_id.remove(&public_id) {
            self.account_remove(&old);
            if self
                .appendable_by_lane
                .get(&old.entry.lane)
                .is_some_and(|id| id == &public_id)
            {
                self.appendable_by_lane.remove(&old.entry.lane);
            }
            retired.push(old.entry);
        }
        self.next_seq = self.next_seq.wrapping_add(1);
        let seq = self.next_seq;
        let record = CachedRecord::new(Arc::new(entry), seq);
        self.account_add(&record);
        self.by_id.insert(public_id.clone(), record);
        self.lru.push_back((public_id.clone(), seq));
        if appendable {
            self.appendable_by_lane.insert(lane, public_id.clone());
        }
        self.enforce_budget(max_bytes, &public_id, session, protected_parents, retired);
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
        history: Transcript,
        protected_parents: &HashSet<String>,
        retired: &mut Vec<Arc<CacheEntry>>,
    ) -> Option<Transcript> {
        self.update_history_with_budget(
            public_id,
            history,
            Self::connection_budget(),
            protected_parents,
            retired,
        )
    }

    fn update_history_with_budget(
        &mut self,
        public_id: &str,
        history: Transcript,
        max_bytes: usize,
        protected_parents: &HashSet<String>,
        retired: &mut Vec<Arc<CacheEntry>>,
    ) -> Option<Transcript> {
        let Some(existing) = self.by_id.get(public_id) else {
            return Some(history);
        };
        let updated = CacheEntry {
            lane: existing.entry.lane.clone(),
            public_id: existing.entry.public_id.clone(),
            session: existing.entry.session,
            history,
            controls: existing.entry.controls.clone(),
            strip_encrypted: existing.entry.strip_encrypted,
            appendable: existing.entry.appendable,
        };
        self.commit_entry(updated, max_bytes, protected_parents, retired);
        None
    }

    pub(super) fn get_for_session(
        &mut self,
        public_id: &str,
        session: Option<[u8; 32]>,
    ) -> Option<Arc<CacheEntry>> {
        let matched = self
            .by_id
            .get(public_id)
            .filter(|record| record.entry.session == session)
            .map(|record| record.entry.clone())?;
        self.touch(public_id);
        Some(matched)
    }

    pub(super) fn get_appendable(&mut self, lane: &LaneKey) -> Option<Arc<CacheEntry>> {
        let public_id = self.appendable_by_lane.get(lane)?.clone();
        let entry = self
            .by_id
            .get(&public_id)
            .filter(|record| record.entry.lane == *lane && record.entry.appendable)
            .map(|record| record.entry.clone())?;
        self.touch(&public_id);
        Some(entry)
    }

    pub(super) fn remove_by_id(
        &mut self,
        lane: &LaneKey,
        public_id: &str,
        session: Option<Option<[u8; 32]>>,
    ) -> Option<Arc<CacheEntry>> {
        let matches = self.by_id.get(public_id).is_some_and(|record| {
            record.entry.lane == *lane
                && session.is_none_or(|expected| record.entry.session == expected)
        });
        if !matches {
            return None;
        }
        let removed = self.by_id.remove(public_id)?;
        self.account_remove(&removed);
        if self
            .appendable_by_lane
            .get(lane)
            .is_some_and(|id| id == public_id)
        {
            self.appendable_by_lane.remove(lane);
        }
        Some(removed.entry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_entry(
        lane: Option<&str>,
        public_id: &str,
        session: Option<[u8; 32]>,
        parts: Vec<Snapshot>,
        appendable: bool,
    ) -> CacheEntry {
        CacheEntry {
            lane: lane.map(str::to_owned),
            public_id: public_id.to_owned(),
            session,
            history: Transcript {
                parts,
                items: 1,
                bytes: 128,
                ..Transcript::default()
            },
            controls: Snapshot::in_memory(b"{}".to_vec()),
            strip_encrypted: false,
            appendable,
        }
    }

    #[test]
    fn update_history_evicts_over_budget_while_protecting_fork_parents_and_other_sessions() {
        let mut cache = EntryCache::default();
        let session_a = Some([1u8; 32]);
        let session_b = Some([2u8; 32]);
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
            .map(|r| {
                r.own_bytes
                    + r.snapshot_refs.iter().map(|&(_, b)| b).sum::<usize>()
                    + r.payload_ref.map_or(0, |(_, b)| b)
            })
            .sum();
        assert!(bytes_before < single_sum);

        // Grow `target_a` via `update_history` with a tight budget that requires
        // evicting `evictable_a`, while keeping `parent_a` (protected) and `other_b`.
        let big_steer = Snapshot::in_memory(vec![b's'; 900]);
        let mut updated_history = Transcript {
            parts: vec![parent_snap, big_steer],
            items: 2,
            bytes: 1100,
            ..Transcript::default()
        };
        updated_history.resource_bindings.insert(
            "file_abc".to_owned(),
            urp::MediaResource {
                protocol: crate::urp::ProviderProtocol::Responses,
                provider_id: Some("prov_1".to_owned()),
                channel_id: Some("chan_1".to_owned()),
                credential_scope: Some("cred_1".to_owned()),
            },
        );
        let budget = bytes_before + 500;
        let unused = cache.update_history_with_budget(
            "target_a",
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
