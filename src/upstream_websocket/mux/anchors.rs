use super::super::*;
use super::table::MAX_NAMES;
use history::{Digest, ProjectedBase};
use pool::Anchor;

/// What one upstream lane (`stream_id`) still caches. Upstream keeps only the
/// latest response per lane, so a new turn on a lane evicts the response of
/// the previous one. This mirror lets Monoize trust exactly those parents.
#[derive(Clone, Default)]
struct Held {
    /// `slot_gen` of the turn whose response the lane caches; 0 for none.
    slot_gen: u64,
    /// The fork-visible anchor published for that response.
    key: Option<(Digest, String)>,
    /// A later response of the same lane chain extends this one.
    ancestor: bool,
    /// Another lane resolved this response as its parent.
    forked: bool,
    used: u64,
}

impl Held {
    /// Eviction preference among free lanes: lower ranks lose their response first.
    fn rank(&self, index: usize, prefer: Option<(usize, u64)>) -> u8 {
        if self.slot_gen == 0 {
            0
        } else if prefer == Some((index + 1, self.slot_gen)) && !self.forked {
            // The parent of the turn about to run: its child supersedes it.
            1
        } else if self.ancestor {
            2
        } else {
            3
        }
    }
}

/// Single authority over the per-lane response mirror and the fork-visible
/// anchor indices on a `Hub`, so they can never drift out of sync.
pub(super) struct AnchorIndex {
    by_key: HashMap<(Digest, String), (Arc<Anchor>, usize)>,
    by_identity: HashMap<Digest, Vec<String>>,
    held: [Held; MAX_NAMES],
    clock: u64,
}

impl Default for AnchorIndex {
    fn default() -> Self {
        Self {
            by_key: HashMap::new(),
            by_identity: HashMap::new(),
            held: std::array::from_fn(|_| Held::default()),
            clock: 0,
        }
    }
}

impl AnchorIndex {
    pub(super) fn is_empty(&self) -> bool {
        self.by_key.is_empty()
    }

    pub(super) fn contains_identity(&self, identity: &Digest) -> bool {
        self.by_identity.contains_key(identity)
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    fn unlink(&mut self, identity: Digest, public: &str) -> Option<usize> {
        let (_, index) = self.by_key.remove(&(identity, public.to_owned()))?;
        if let Some(list) = self.by_identity.get_mut(&identity) {
            list.retain(|p| p != public);
            if list.is_empty() {
                self.by_identity.remove(&identity);
            }
        }
        Some(index)
    }

    /// Forgets what lane `index` caches: its next turn replaces it upstream.
    fn evict(&mut self, index: usize) {
        if let Some((identity, public)) = std::mem::take(&mut self.held[index]).key {
            self.unlink(identity, &public);
        }
    }

    /// Picks the free lane (`free` bit mask) whose cached response is worth the
    /// least: none, then the running turn's own parent, then ancestors, then
    /// other chains' tips, the least recently used first. Empty lanes keep the
    /// round-robin order starting at `cursor` so freed lanes cool down.
    pub(super) fn claim(
        &mut self,
        free: u32,
        cursor: usize,
        prefer: Option<(usize, u64)>,
    ) -> Option<usize> {
        let index = (0..MAX_NAMES)
            .map(|offset| (cursor + offset) % MAX_NAMES)
            .filter(|index| free & (1u32 << index) != 0)
            .enumerate()
            .min_by_key(|&(order, index)| {
                let held = &self.held[index];
                match held.rank(index, prefer) {
                    0 => (0, order as u64),
                    rank => (rank, held.used),
                }
            })?
            .1;
        self.evict(index);
        Some(index)
    }

    /// Records that lane `slot` now caches a completed response. `anchor`
    /// makes it resolvable by other lanes; `parent` is the lane slot holding
    /// the response this one extends.
    pub(super) fn record(
        &mut self,
        slot: (usize, u64),
        identity: Option<Digest>,
        anchor: Option<Arc<Anchor>>,
        parent: Option<(usize, u64)>,
    ) {
        let index = slot.0 - 1;
        self.evict(index);
        if let Some((parent, slot_gen)) = parent
            && let Some(held) = self.held.get_mut(parent - 1)
            && held.slot_gen == slot_gen
        {
            held.ancestor = true;
        }
        let used = self.tick();
        let key = identity.zip(anchor).map(|(identity, anchor)| {
            let public = anchor.public.clone();
            if let Some(previous) = self.unlink(identity, &public) {
                self.held[previous].key = None;
            }
            self.by_key
                .insert((identity, public.clone()), (anchor, index));
            self.by_identity
                .entry(identity)
                .or_default()
                .push(public.clone());
            (identity, public)
        });
        self.held[index] = Held {
            slot_gen: slot.1,
            key,
            used,
            ..Held::default()
        };
    }

    /// Lane `slot` no longer caches a usable response.
    pub(super) fn forget(&mut self, slot: (usize, u64)) {
        if self.holds(slot) {
            self.evict(slot.0 - 1);
        }
    }

    pub(super) fn holds(&self, (id, slot_gen): (usize, u64)) -> bool {
        slot_gen != 0
            && self
                .held
                .get(id.wrapping_sub(1))
                .is_some_and(|held| held.slot_gen == slot_gen)
    }

    /// Upstream rejected this parent: its lane no longer caches it.
    pub(super) fn remove(&mut self, identity: Digest, public: &str) {
        if let Some(index) = self.unlink(identity, public) {
            self.held[index] = Held::default();
        }
    }

    /// Marks the anchor `public` as a parent another lane is continuing.
    pub(super) fn mark_forked(&mut self, identity: Digest, public: &str) {
        let used = self.tick();
        if let Some(&(_, index)) = self.by_key.get(&(identity, public.to_owned())) {
            let held = &mut self.held[index];
            held.forked = true;
            held.used = used;
        }
    }

    pub(super) fn get_explicit(
        &self,
        identity: Digest,
        public: &str,
        policy: Digest,
    ) -> Option<Arc<Anchor>> {
        self.by_key
            .get(&(identity, public.to_owned()))
            .filter(|(a, _)| a.policy == policy)
            .map(|(a, _)| a.clone())
    }

    pub(super) fn collect_for_identity(
        &self,
        identity: Digest,
        policy: Digest,
    ) -> Option<Vec<Arc<Anchor>>> {
        let publics = self.by_identity.get(&identity)?;
        Some(
            publics
                .iter()
                .filter_map(|p| self.by_key.get(&(identity, p.clone())))
                .filter(|(a, _)| a.policy == policy)
                .map(|(a, _)| a.clone())
                .collect(),
        )
    }
}

pub(super) fn match_explicit(
    history: &History,
    anchor: Arc<Anchor>,
) -> Option<(Arc<Anchor>, usize, Option<ProjectedBase>)> {
    let matched = history.explicit(&anchor.tip)?;
    Some((anchor, matched.offset, matched.projected_base))
}

pub(super) fn match_best_tail(
    history: &History,
    candidates: Vec<Arc<Anchor>>,
) -> Option<(Arc<Anchor>, usize, Option<ProjectedBase>)> {
    candidates
        .into_iter()
        .filter_map(|anchor| {
            let len = history.tail(&anchor.tip)?;
            Some((anchor, len, None))
        })
        .max_by_key(|(_, len, _)| *len)
}
