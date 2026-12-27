//! HTTP response history for `previous_response_id`.
//!
//! An entry shares the input parts of the entry it extends, so a chain of `n`
//! turns stores its history about once instead of `n` growing copies. Older
//! entries keep their own parts alive until LRU eviction drops them, which it
//! does first, so under memory pressure a chain converges to one shared copy.

use crate::keyed_hash::Digest;
use crate::payload::{SharedLedger, Snapshot, contains_spool_marker_bytes, push_merged};
use crate::urp::{
    Transcript,
    units::{self, Unit, UnitRef},
};
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

/// A compact JSON array of [`units`]. `None` when they must never enter the history, because a text
/// of them only names a file that is gone after this request.
fn encode(units: &[UnitRef<'_>]) -> Option<Vec<u8>> {
    let bytes = serde_json::to_vec(units).ok()?;
    (!contains_spool_marker_bytes(&bytes)).then_some(bytes)
}

/// The digest of a conversation, however it was split into parts. That of input and output chains
/// the digest of the input with the units of the output.
struct UnitHasher(xxhash_rust::xxh3::Xxh3);

impl UnitHasher {
    fn new() -> Self {
        Self(crate::keyed_hash::hasher())
    }

    fn after(digest: Digest) -> Self {
        let mut hasher = Self::new();
        hasher.0.update(&digest);
        hasher
    }

    fn feed(&mut self, unit: &UnitRef<'_>) {
        unit.hash_to(&mut self.0);
    }

    fn digest(&self) -> Digest {
        crate::keyed_hash::digest(&self.0)
    }
}

/// The entry a new request may extend, copied out of the store.
pub(super) struct Candidate {
    id: String,
    generation: u64,
    parts: Vec<Snapshot>,
    input: Extent,
    output: Snapshot,
    whole: Extent,
}

/// A stretch from the start of a conversation.
#[derive(Clone, Copy)]
struct Extent {
    units: usize,
    /// Logical JSON bytes.
    bytes: usize,
    digest: Digest,
}

impl Extent {
    fn fits_limits(&self) -> bool {
        let settings = crate::runtime_settings::current();
        self.units <= settings.response_history_max_items
            && self.bytes <= settings.response_history_max_entry_bytes
    }
}

/// The input of a response that enters the history once the response completes.
pub(super) struct PendingInput {
    shared: Vec<Snapshot>,
    /// Parts after `shared`: the replayed parent output, then the new units.
    appended: Vec<Snapshot>,
    extent: Extent,
    parent: Option<(String, u64)>,
}

impl PendingInput {
    /// Reuses the parts of the candidate when `input` starts with the exact input of the candidate,
    /// or with its input and output. Only what follows them is written.
    pub(super) fn new(input: &Transcript, candidate: Option<Candidate>) -> Option<Self> {
        let units: Vec<_> = units::split(input).collect();
        let mut hasher = UnitHasher::new();
        // Chains this request's digest at the candidate's input boundary, as
        // the candidate's own full digest chains its input digest.
        let mut full: Option<UnitHasher> = None;
        // `Some(true)`: the request replays the candidate's output as well.
        let mut matched = None;
        for index in 0..=units.len() {
            if let Some(c) = candidate.as_ref().filter(|_| index > 0) {
                if index == c.input.units {
                    let digest = hasher.digest();
                    if digest == c.input.digest {
                        matched = Some(false);
                    }
                    full = (c.whole.units > index).then(|| UnitHasher::after(digest));
                }
                if index == c.whole.units
                    && full
                        .as_ref()
                        .is_some_and(|full| full.digest() == c.whole.digest)
                {
                    matched = Some(true);
                }
            }
            if let Some(unit) = units.get(index) {
                hasher.feed(unit);
                if let Some(full) = full.as_mut() {
                    full.feed(unit);
                }
            }
        }
        let (parts, replayed, known, parent) = match (candidate, matched) {
            (Some(c), Some(replays_output)) => {
                let known = if replays_output { c.whole } else { c.input };
                let parent = Some((c.id, c.generation));
                (
                    c.parts,
                    replays_output.then_some(c.output),
                    Some(known),
                    parent,
                )
            }
            _ => (Vec::new(), None, None, None),
        };
        let (shared, bytes) = known.map_or((0, 0), |known| (known.units, known.bytes));
        let fresh = match &units[shared..] {
            [] => None,
            fresh => Some(encode(fresh)?),
        };
        let extent = Extent {
            units: units.len(),
            bytes: bytes + fresh.as_ref().map_or(0, Vec::len),
            digest: hasher.digest(),
        };
        if !extent.fits_limits() {
            return None;
        }
        Some(Self {
            shared: parts,
            appended: replayed
                .into_iter()
                .chain(fresh.map(Snapshot::cached).transpose().ok()?)
                .collect(),
            extent,
            parent,
        })
    }

    /// The entry for this input and its response `output`. Parts merge here,
    /// after the response, which keeps the rewrite off the request path.
    pub(super) fn finish(self, scope: String, output: &Transcript) -> Option<HistoryEntry> {
        let units: Vec<_> = units::split(output).collect();
        let mut full = UnitHasher::after(self.extent.digest);
        units.iter().for_each(|unit| full.feed(unit));
        let output = encode(&units)?;
        let whole = Extent {
            units: self.extent.units + units.len(),
            bytes: self.extent.bytes + output.len(),
            digest: full.digest(),
        };
        if !whole.fits_limits() {
            return None;
        }
        let mut parts = self.shared;
        for part in self.appended {
            push_merged(&mut parts, part, Snapshot::cached).ok()?;
        }
        Some(HistoryEntry {
            scope,
            parts,
            input: self.extent,
            output: Snapshot::cached(output).ok()?,
            whole,
            parent: self.parent,
            generation: 0,
            children: 0,
            seq: 0,
            last_used: Instant::now(),
        })
    }
}

pub(super) struct HistoryEntry {
    pub(super) scope: String,
    parts: Vec<Snapshot>,
    input: Extent,
    output: Snapshot,
    /// Input and output.
    whole: Extent,
    /// The entry this one extends, by id and the generation it had then.
    parent: Option<(String, u64)>,
    generation: u64,
    children: usize,
    seq: u64,
    last_used: Instant,
}

impl HistoryEntry {
    fn snapshots(&self) -> impl Iterator<Item = &Snapshot> {
        self.parts.iter().chain(std::iter::once(&self.output))
    }

    fn own_bytes(&self, id: &str) -> usize {
        size_of::<Self>()
            .saturating_add(id.len().saturating_mul(2))
            .saturating_add(self.scope.capacity())
            .saturating_add(self.parts.capacity().saturating_mul(size_of::<Snapshot>()))
    }

    /// Input and output in order.
    #[cfg(test)]
    pub(super) fn load(&self) -> Option<Transcript> {
        load(self.snapshots())
    }
}

pub(super) fn load<'a>(parts: impl IntoIterator<Item = &'a Snapshot>) -> Option<Transcript> {
    let mut all: Vec<Unit> = Vec::new();
    for part in parts {
        let part = part.read_bytes().ok()?;
        all.extend(serde_json::from_slice::<Vec<Unit>>(&part).ok()?);
    }
    Some(units::join(all))
}

#[derive(Default)]
pub(crate) struct ResponseHistoryStore {
    pub(super) entries: HashMap<String, HistoryEntry>,
    lru: VecDeque<(String, u64)>,
    /// The most recent entry of each scope: the parent a full resend extends.
    latest: HashMap<String, String>,
    shared: SharedLedger,
    own_bytes: usize,
    /// Entries no other entry extends; `response_history_max_entries` bounds these.
    tips: usize,
    next: u64,
    limits: Option<(usize, usize)>,
}

impl ResponseHistoryStore {
    fn resident_bytes(&self) -> usize {
        self.own_bytes.saturating_add(self.shared.total())
    }

    fn bump(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    pub(crate) fn cleanup(&mut self) {
        let settings = crate::runtime_settings::current();
        let idle = Duration::from_secs(settings.response_history_ttl_secs as u64);
        let limits = (
            settings.response_history_max_items,
            settings.response_history_max_entry_bytes,
        );
        if self.limits != Some(limits) {
            self.limits = Some(limits);
            let oversized: Vec<String> = self
                .entries
                .iter()
                .filter(|(_, entry)| !entry.whole.fits_limits())
                .map(|(id, _)| id.clone())
                .collect();
            for id in oversized {
                self.remove(&id);
            }
        }
        while let Some((id, seq)) = self.lru.front().cloned() {
            let over = self.tips > settings.response_history_max_entries
                || self.resident_bytes()
                    > settings
                        .response_history_max_bytes
                        .min(crate::resources::memory::target());
            match self.entries.get(&id).filter(|entry| entry.seq == seq) {
                Some(entry) if !over && entry.last_used.elapsed() < idle => break,
                Some(_) => {
                    self.remove(&id);
                }
                None => {}
            }
            self.lru.pop_front();
        }
    }

    fn compact_lru(&mut self) {
        if self.lru.len() <= self.entries.len().saturating_mul(4).max(64) {
            return;
        }
        let entries = &self.entries;
        self.lru
            .retain(|(id, seq)| entries.get(id).is_some_and(|entry| entry.seq == *seq));
    }

    fn remove(&mut self, id: &str) {
        let Some(entry) = self.entries.remove(id) else {
            return;
        };
        for snapshot in entry.snapshots() {
            self.shared.remove(snapshot.ptr_id());
        }
        self.own_bytes = self.own_bytes.saturating_sub(entry.own_bytes(id));
        if entry.children == 0 {
            self.tips = self.tips.saturating_sub(1);
        }
        if let Some((parent, generation)) = &entry.parent
            && let Some(parent) = self
                .entries
                .get_mut(parent)
                .filter(|parent| parent.generation == *generation)
        {
            parent.children -= 1;
            if parent.children == 0 {
                self.tips += 1;
            }
        }
        if self
            .latest
            .get(&entry.scope)
            .is_some_and(|latest| latest == id)
        {
            self.latest.remove(&entry.scope);
        }
    }

    /// The entry a request extends: its explicit parent, else the scope's latest.
    pub(super) fn candidate(&self, scope: &str, previous: Option<&str>) -> Option<Candidate> {
        let id = match previous {
            Some(id) => id,
            None => self.latest.get(scope)?,
        };
        let entry = self.entries.get(id).filter(|entry| entry.scope == scope)?;
        Some(Candidate {
            id: id.to_owned(),
            generation: entry.generation,
            parts: entry.parts.clone(),
            input: entry.input,
            output: entry.output.clone(),
            whole: entry.whole,
        })
    }

    /// The stored parts of `id` within `scope`, marking the entry used.
    pub(super) fn touch(&mut self, id: &str, scope: &str) -> Option<Vec<Snapshot>> {
        let seq = self.bump();
        let entry = self
            .entries
            .get_mut(id)
            .filter(|entry| entry.scope == scope)?;
        entry.seq = seq;
        entry.last_used = Instant::now();
        let snapshots = entry.snapshots().cloned().collect();
        self.lru.push_back((id.to_owned(), seq));
        self.compact_lru();
        Some(snapshots)
    }

    // IDs come from the upstream (or a minted fallback) and are unique only per
    // upstream. The first scope that commits an ID owns it; a later commit in
    // that scope replaces its own entry.
    pub(super) fn insert(&mut self, id: String, mut entry: HistoryEntry) {
        if !entry.whole.fits_limits() {
            return;
        }
        match self.entries.get(&id) {
            Some(existing) if existing.scope != entry.scope => return,
            Some(_) => self.remove(&id),
            None => {}
        }
        entry.generation = self.bump();
        entry.seq = entry.generation;
        for snapshot in entry.snapshots() {
            self.shared.add(snapshot.ptr_id(), snapshot.stored_bytes());
        }
        self.own_bytes = self.own_bytes.saturating_add(entry.own_bytes(&id));
        self.tips += 1;
        if let Some((parent, generation)) = &entry.parent
            && let Some(parent) = self
                .entries
                .get_mut(parent)
                .filter(|parent| parent.generation == *generation)
        {
            if parent.children == 0 {
                self.tips -= 1;
            }
            parent.children += 1;
        }
        self.latest.insert(entry.scope.clone(), id.clone());
        self.lru.push_back((id.clone(), entry.seq));
        self.entries.insert(id, entry);
        self.compact_lru();
        self.cleanup();
    }
}
