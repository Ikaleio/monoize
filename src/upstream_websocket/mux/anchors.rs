use super::super::*;
use history::Digest;
use pool::{Anchor, ParentMatch, is_cheap_to_lose};
use tokio::time::Instant;

/// What it costs to overwrite a lane, cheapest first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::upstream_websocket) enum Loss {
    Nothing,
    /// An agent went on from this tool call, and nobody branches off in the
    /// middle of its work.
    PastCall,
    /// Its conversation is two turns ahead, at rest or cheap to send again.
    Little,
    /// The response that the new one continues. Its own conversation pays, and
    /// only if it branches off here again.
    Parent,
    /// A first answer. It often stays the only one, and at worst the second
    /// turn sends everything again.
    First,
    Much,
}

/// One upstream stream caches only its latest completed response. Keeping the
/// anchor on that slot makes eviction and unpublishing a single operation.
#[derive(Default)]
struct Held {
    slot_gen: u64,
    identity: Option<Digest>,
    hint: Option<Digest>,
    anchor: Option<Arc<Anchor>>,
    parent: Option<(usize, u64)>,
    /// How many turns the conversation went on from here, counted up to two.
    turns_ahead: u8,
    /// Forks that the upstream may still have to load this response for.
    starting_forks: usize,
    cached_bytes: usize,
    used: Option<Instant>,
}

impl Held {
    fn loss(&self, is_parent: bool, now: Instant) -> Loss {
        let Some(used) = self.used else {
            return Loss::Nothing;
        };
        let ends_in_call = || self.anchor.as_ref().is_some_and(|a| a.tip.ends_in_call());
        if is_parent {
            Loss::Parent
        } else if self.turns_ahead > 0 && ends_in_call() {
            Loss::PastCall
        } else if self.turns_ahead > 1 || is_cheap_to_lose(self.cached_bytes, used, now) {
            Loss::Little
        } else if self.anchor.as_ref().is_some_and(|a| !a.tip.ongoing) {
            Loss::First
        } else {
            Loss::Much
        }
    }

    fn rank(&self, is_parent: bool, now: Instant) -> (Loss, u32, Option<Instant>) {
        let loss = self.loss(is_parent, now);
        // Use LRU within size classes instead of evicting a hot lane for
        // a few bytes. Replaying a multi-MiB tip costs much more than a KB.
        let size = match loss {
            Loss::First | Loss::Much => self.cached_bytes.ilog2(),
            _ => 0,
        };
        (loss, size, self.used)
    }
}

pub(super) struct AnchorIndex {
    held: Box<[Held]>,
}

impl AnchorIndex {
    pub(super) fn new(max_named: usize) -> Self {
        Self {
            held: std::iter::repeat_with(Held::default)
                .take(max_named)
                .collect(),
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

    /// The lanes whose response a starting fork still needs.
    pub(super) fn needed(&self) -> u128 {
        self.held
            .iter()
            .enumerate()
            .filter(|(_, held)| held.starting_forks > 0)
            .fold(0, |lanes, (index, _)| lanes | 1u128 << index)
    }

    /// The least that a new conversation has to overwrite in `free`.
    pub(super) fn cheapest(&self, free: u128) -> Option<Loss> {
        let now = Instant::now();
        self.held
            .iter()
            .enumerate()
            .filter(|(index, _)| free & (1u128 << index) != 0)
            .map(|(_, held)| held.loss(false, now))
            .min()
    }

    /// Takes the lane of `free` that is cheapest to overwrite. Without `evict`,
    /// a lane that somebody is likely to continue does not count.
    pub(super) fn claim(
        &mut self,
        free: u128,
        cursor: usize,
        parent: Option<usize>,
        evict: bool,
    ) -> Option<usize> {
        let now = Instant::now();
        // min_by_key preserves cursor order for equally ranked empty slots.
        let (_, index) = (cursor..self.held.len())
            .chain(0..cursor)
            .filter(|index| free & (1u128 << index) != 0)
            .map(|index| (self.held[index].rank(parent == Some(index), now), index))
            .filter(|((loss, ..), _)| evict || *loss < Loss::Much)
            .min_by_key(|(rank, _)| *rank)?;
        self.held[index] = Held::default();
        Some(index)
    }

    pub(super) fn record(
        &mut self,
        slot: (usize, u64),
        scope: &pool::Scope,
        anchor: Option<Arc<Anchor>>,
        parent: Option<(usize, u64)>,
        cached_bytes: usize,
    ) {
        if let Some(held) = parent.and_then(|parent| self.get_mut(parent)) {
            held.turns_ahead = held.turns_ahead.max(1);
            let grandparent = held.parent;
            if let Some(held) = grandparent.and_then(|slot| self.get_mut(slot)) {
                held.turns_ahead = 2;
            }
        }
        if let (Some(identity), Some(anchor)) = (scope.identity, &anchor) {
            self.remove(identity, &anchor.public);
        }
        self.held[slot.0 - 1] = Held {
            slot_gen: slot.1,
            identity: scope.identity,
            hint: scope.hint,
            anchor,
            parent,
            cached_bytes,
            used: Some(Instant::now()),
            ..Held::default()
        };
    }

    fn get_mut(&mut self, (id, slot_gen): (usize, u64)) -> Option<&mut Held> {
        self.held
            .get_mut(id - 1)
            .filter(|held| held.slot_gen == slot_gen)
    }

    pub(super) fn forget(&mut self, slot: (usize, u64)) {
        if let Some(held) = self.get_mut(slot) {
            *held = Held::default();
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

    pub(super) fn parent_matches(&self, slot: (usize, u64), identity: Option<Digest>) -> bool {
        identity.is_some() && self.holds(slot) && self.held[slot.0 - 1].identity == identity
    }

    /// Nothing overwrites `parent` until the fork releases it.
    pub(super) fn start_fork(&mut self, parent: (usize, u64)) {
        if let Some(held) = self.get_mut(parent) {
            held.starting_forks += 1;
            held.used = Some(Instant::now());
        }
    }

    pub(super) fn release(&mut self, parent: (usize, u64)) {
        // A steering successor replaces the response without a new generation.
        if let Some(held) = self.get_mut(parent) {
            held.starting_forks = held.starting_forks.saturating_sub(1);
        }
    }

    /// At most 128 entries. A probe never consumes or changes any candidate.
    pub(super) fn resolve(
        &self,
        history: &History,
        previous: Option<&str>,
        scope: &pool::Scope,
        eligible: u128,
    ) -> Option<ParentMatch> {
        let identity = scope.identity?;
        self.held
            .iter()
            .enumerate()
            .filter_map(|(index, held)| {
                if held.identity != Some(identity) || eligible & (1u128 << index) == 0 {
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
