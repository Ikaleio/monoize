//! HTTP response history for `previous_response_id`.
//!
//! An entry shares the input parts of the entry it extends, so a chain of `n`
//! turns stores its history about once instead of `n` growing copies. Older
//! entries keep their own parts alive until LRU eviction drops them, which it
//! does first, so under memory pressure a chain converges to one shared copy.

use crate::keyed_hash::Digest;
use crate::payload::{SharedLedger, Snapshot, contains_spool_marker_bytes, push_merged};
use crate::urp::{
    Message, Node, Transcript,
    units::{self, Unit},
};
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

/// A compact JSON array of [`units`] with the start offset of every element. The digest of a unit
/// tells one message with two nodes from two messages.
pub(super) struct EncodedUnits {
    bytes: Vec<u8>,
    starts: Vec<usize>,
}

impl EncodedUnits {
    /// `None` for a conversation that must never enter the history, because a text of it only
    /// names a file that is gone after this request.
    pub(super) fn new(messages: &[Message], nodes: &[&Node]) -> Option<Self> {
        let mut bytes = vec![b'['];
        let mut starts = Vec::with_capacity(nodes.len());
        for unit in units::split(messages, nodes) {
            if !starts.is_empty() {
                bytes.push(b',');
            }
            starts.push(bytes.len());
            serde_json::to_writer(&mut bytes, &unit).ok()?;
        }
        bytes.push(b']');
        (!contains_spool_marker_bytes(&bytes)).then_some(Self { bytes, starts })
    }

    pub(super) fn count(&self) -> usize {
        self.starts.len()
    }

    /// Without the brackets.
    pub(super) fn len(&self) -> usize {
        self.bytes.len() - 2
    }

    fn unit(&self, index: usize) -> &[u8] {
        let end = self
            .starts
            .get(index + 1)
            .map_or(self.bytes.len() - 1, |next| next - 1);
        &self.bytes[self.starts[index]..end]
    }

    /// The JSON array of the units from `index` on.
    fn tail(&self, index: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.bytes.len() - self.starts[index] + 1);
        out.push(b'[');
        out.extend_from_slice(&self.bytes[self.starts[index]..]);
        out
    }
}

/// Keyed hash over length-prefixed units: a digest identifies an exact
/// conversation however it was split into parts. A full digest chains the
/// input digest with the units of the output.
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

    fn feed(&mut self, unit: &[u8]) {
        self.0.update(&(unit.len() as u64).to_le_bytes());
        self.0.update(unit);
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
    input_count: usize,
    input_digest: Digest,
    output: Snapshot,
    total: usize,
    full_digest: Digest,
}

/// The input of a response that enters the history once the response completes.
pub(super) struct PendingInput {
    shared: Vec<Snapshot>,
    /// Parts after `shared`: the replayed parent output, then the new units.
    appended: Vec<Snapshot>,
    count: usize,
    bytes: usize,
    digest: Digest,
    parent: Option<(String, u64)>,
}

impl PendingInput {
    /// Reuses the parts of the candidate when `encoded` starts with the exact
    /// input of the candidate, or with its input and output.
    pub(super) fn new(encoded: &EncodedUnits, candidate: Option<Candidate>) -> Option<Self> {
        let mut hasher = UnitHasher::new();
        // Chains this request's digest at the candidate's input boundary, as
        // the candidate's own full digest chains its input digest.
        let mut full: Option<UnitHasher> = None;
        // `Some(true)`: the request replays the candidate's output as well.
        let mut matched = None;
        let mut shared = 0;
        for index in 0..=encoded.count() {
            if let Some(c) = candidate.as_ref().filter(|_| index > 0) {
                if index == c.input_count {
                    let digest = hasher.digest();
                    if digest == c.input_digest {
                        (matched, shared) = (Some(false), index);
                    }
                    full = (c.total > index).then(|| UnitHasher::after(digest));
                }
                if index == c.total
                    && full
                        .as_ref()
                        .is_some_and(|full| full.digest() == c.full_digest)
                {
                    (matched, shared) = (Some(true), index);
                }
            }
            if let Some(unit) = (index < encoded.count()).then(|| encoded.unit(index)) {
                hasher.feed(unit);
                if let Some(full) = full.as_mut() {
                    full.feed(unit);
                }
            }
        }
        let (parts, replayed, parent) = match (candidate, matched) {
            (Some(c), Some(replays_output)) => (
                c.parts,
                replays_output.then_some(c.output),
                Some((c.id, c.generation)),
            ),
            _ => (Vec::new(), None, None),
        };
        let delta = (shared < encoded.count()).then(|| encoded.tail(shared));
        Some(Self {
            shared: parts,
            appended: replayed
                .into_iter()
                .chain(delta.map(Snapshot::cached).transpose().ok()?)
                .collect(),
            count: encoded.count(),
            bytes: encoded.len(),
            digest: hasher.digest(),
            parent,
        })
    }

    pub(super) fn count(&self) -> usize {
        self.count
    }

    pub(super) fn bytes(&self) -> usize {
        self.bytes
    }

    /// The entry for this input and its response `output`. Parts merge here,
    /// after the response, which keeps the rewrite off the request path.
    pub(super) fn finish(self, scope: String, output: EncodedUnits) -> Option<HistoryEntry> {
        let mut parts = self.shared;
        for part in self.appended {
            push_merged(&mut parts, part, Snapshot::cached).ok()?;
        }
        let mut full = UnitHasher::after(self.digest);
        for index in 0..output.count() {
            full.feed(output.unit(index));
        }
        Some(HistoryEntry {
            scope,
            parts,
            input_count: self.count,
            input_digest: self.digest,
            total: self.count + output.count(),
            full_digest: full.digest(),
            bytes: self.bytes + output.len(),
            output: Snapshot::cached(output.bytes).ok()?,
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
    input_count: usize,
    input_digest: Digest,
    output: Snapshot,
    total: usize,
    full_digest: Digest,
    /// Logical JSON bytes of input and output.
    bytes: usize,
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
                .filter(|(_, entry)| entry.total > limits.0 || entry.bytes > limits.1)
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
            input_count: entry.input_count,
            input_digest: entry.input_digest,
            output: entry.output.clone(),
            total: entry.total,
            full_digest: entry.full_digest,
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
        let settings = crate::runtime_settings::current();
        if entry.total > settings.response_history_max_items
            || entry.bytes > settings.response_history_max_entry_bytes
        {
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
