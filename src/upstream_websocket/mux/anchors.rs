use super::super::*;
use history::Digest;
use pool::{Anchor, ParentMatch};

/// One upstream stream caches only its latest completed response. Keeping the
/// anchor on that slot makes eviction and unpublishing a single operation.
#[derive(Default)]
struct Held {
    slot_gen: u64,
    identity: Option<Digest>,
    hint: Option<Digest>,
    anchor: Option<Arc<Anchor>>,
    exclusive: bool,
    ancestor: bool,
    forked: bool,
    cached_bytes: usize,
    used: u64,
}

impl Held {
    fn rank(&self, index: usize, prefer: Option<(usize, u64)>) -> (u8, u32, u64) {
        if prefer == Some((index + 1, self.slot_gen)) {
            (0, 0, 0)
        } else if self.slot_gen == 0 {
            (1, 0, 0)
        } else if self.ancestor && !self.forked {
            (2, 0, self.used)
        } else {
            // Use LRU within size classes instead of evicting a hot lane for
            // a few bytes. Replaying a multi-MiB tip costs much more than a KB.
            (3, self.cached_bytes.max(1024).ilog2(), self.used)
        }
    }
}

pub(super) struct AnchorIndex {
    held: Box<[Held]>,
    clock: u64,
}

impl AnchorIndex {
    pub(super) fn new(max_named: usize) -> Self {
        Self {
            held: std::iter::repeat_with(Held::default)
                .take(max_named)
                .collect(),
            clock: 0,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.held.iter().all(|h| h.anchor.is_none())
    }

    pub(super) fn affinity(&self, scope: &pool::Scope) -> u8 {
        self.held
            .iter()
            .filter(|h| h.anchor.as_ref().is_some_and(|a| a.policy == scope.policy))
            .map(|h| scope.affinity(h.identity, h.hint))
            .max()
            .unwrap_or(0)
    }

    pub(super) fn clear(&mut self) {
        self.held.fill_with(Held::default);
    }

    pub(super) fn claim(
        &mut self,
        free: u128,
        cursor: usize,
        prefer: Option<(usize, u64)>,
    ) -> Option<usize> {
        // min_by_key preserves cursor order for equally ranked empty slots.
        let index = (cursor..self.held.len())
            .chain(0..cursor)
            .filter(|index| free & (1u128 << index) != 0)
            .min_by_key(|&index| self.held[index].rank(index, prefer))?;
        self.held[index] = Held::default();
        Some(index)
    }

    pub(super) fn record(
        &mut self,
        slot: (usize, u64),
        scope: &pool::Scope,
        anchor: Option<Arc<Anchor>>,
        parent: Option<(usize, u64)>,
        exclusive: bool,
        cached_bytes: usize,
    ) {
        if let Some((id, slot_gen)) = parent
            && self.held[id - 1].slot_gen == slot_gen
        {
            self.held[id - 1].ancestor = true;
        }
        if let (Some(identity), Some(anchor)) = (scope.identity, &anchor) {
            self.remove(identity, &anchor.public);
        }
        self.clock += 1;
        self.held[slot.0 - 1] = Held {
            slot_gen: slot.1,
            identity: scope.identity,
            hint: scope.hint,
            anchor,
            exclusive,
            cached_bytes,
            used: self.clock,
            ..Held::default()
        };
    }

    pub(super) fn forget(&mut self, slot: (usize, u64)) {
        if self.holds(slot) {
            self.held[slot.0 - 1] = Held::default();
        }
    }

    pub(super) fn holds(&self, (id, slot_gen): (usize, u64)) -> bool {
        self.held[id - 1].slot_gen == slot_gen
    }

    pub(super) fn remove(&mut self, identity: Digest, public: &str) {
        if let Some(held) = self.held.iter_mut().find(|held| {
            held.identity == Some(identity)
                && held.anchor.as_ref().is_some_and(|a| a.public == public)
        }) {
            *held = Held::default();
        }
    }

    pub(super) fn parent_matches(
        &self,
        parent: super::ParentSlot,
        identity: Option<Digest>,
    ) -> bool {
        let held = &self.held[parent.slot.0 - 1];
        identity.is_some()
            && held.slot_gen == parent.slot.1
            && held.identity == identity
            && (parent.reuse_slot || !held.exclusive)
    }

    pub(super) fn mark_forked(&mut self, id: usize) {
        self.clock += 1;
        let held = &mut self.held[id - 1];
        held.forked = true;
        held.used = self.clock;
    }

    /// At most 128 entries. A probe never consumes or changes any candidate.
    pub(super) fn resolve(
        &self,
        history: &History,
        previous: Option<&str>,
        scope: &pool::Scope,
        exclusive: bool,
        eligible: u128,
    ) -> Option<ParentMatch> {
        let identity = scope.identity?;
        self.held
            .iter()
            .enumerate()
            .filter_map(|(index, held)| {
                if held.identity != Some(identity)
                    || held.exclusive != exclusive
                    || eligible & (1u128 << index) == 0
                {
                    return None;
                }
                let anchor = held.anchor.as_ref().filter(|a| a.policy == scope.policy)?;
                let mut matched = if let Some(public) = previous {
                    if anchor.public != public {
                        return None;
                    }
                    ParentMatch::explicit(anchor, history.explicit(&anchor.tip)?)
                } else {
                    ParentMatch::auto(anchor, history)?
                };
                matched.slot = Some((index + 1, held.slot_gen));
                matched.matched_hint = scope.matches_hint(held.hint);
                Some(matched)
            })
            .max_by_key(|m| m.rank(history))
    }
}
