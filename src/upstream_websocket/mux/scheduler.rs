use super::super::*;
use super::ParentSlot;
use super::anchors::AnchorIndex;
use super::table::{BoundSlot, Lane, Packet};
use std::sync::atomic::AtomicUsize;

pub(in crate::upstream_websocket) fn headroom(max_active: usize) -> usize {
    (max_active / 4).clamp(1, 16)
}

#[derive(Default)]
pub(in crate::upstream_websocket) struct HubPlacement {
    pub capacity: usize,
    pub affinity: u8,
}

pub(super) struct Table {
    in_use: u128,
    /// An unconfirmed upstream terminal permanently quarantines the stream id.
    pub(super) tainted: u128,
    pub(super) next_gen: u64,
    cursor: usize,
    pub(super) active_lanes: u8,
    pub(super) lanes: Box<[Option<Lane>]>,
    pub(super) anchors: AnchorIndex,
    pub(super) closed: bool,
}

impl Table {
    pub(super) fn new(max_named: usize) -> Self {
        Self {
            in_use: 0,
            tainted: 0,
            next_gen: 0,
            cursor: 0,
            active_lanes: 0,
            lanes: std::iter::repeat_with(|| None).take(max_named).collect(),
            anchors: AnchorIndex::new(max_named),
            closed: false,
        }
    }

    pub(super) fn free(&self) -> u128 {
        !(self.in_use | self.tainted) & (u128::MAX >> (128 - self.lanes.len()))
    }

    pub(super) fn bind_slot(
        &mut self,
        scope: &pool::Scope,
        parent: Option<ParentSlot>,
    ) -> Option<BoundSlot> {
        if self.closed || self.tainted != 0 {
            return None;
        }
        let mut free = self.free();
        if let Some(parent) = parent {
            // A read-only probe may have lost its anchor while waiting for a permit.
            if !self.anchors.parent_matches(parent, scope.identity)
                || (parent.reuse_slot && free & (1u128 << (parent.slot.0 - 1)) == 0)
            {
                return None;
            }
            if !parent.reuse_slot {
                // Preserve the anchor for sibling forks unless it is the only free lane.
                let non_parent_free = free & !(1u128 << (parent.slot.0 - 1));
                if non_parent_free != 0 {
                    free = non_parent_free;
                }
            }
        }
        let prefer = parent.filter(|p| p.reuse_slot).map(|p| p.slot);
        let idx = self.anchors.claim(free, self.cursor, prefer)?;
        if let Some(parent) = parent
            && parent.slot.0 != idx + 1
        {
            self.anchors.mark_forked(parent.slot.0);
        }
        self.in_use |= 1u128 << idx;
        self.cursor = (idx + 1) % self.lanes.len();
        self.next_gen += 1;
        let slot_gen = self.next_gen;
        let budget = crate::runtime_settings::current()
            .responses_ws_queue_max_bytes
            .saturating_add(2 * size_of::<Packet>());
        let channel_cap = (budget / size_of::<Packet>()).clamp(64, 4096);
        let (inbox, frames) = mpsc::channel(channel_cap);
        let queued = Arc::new(AtomicUsize::new(0));
        self.active_lanes += 1;
        self.lanes[idx] = Some(Lane {
            slot_gen,
            inbox: Some(inbox),
            queued: queued.clone(),
            budget,
            identity: scope.identity,
            hint: scope.hint,
            policy: scope.policy,
            awaiting_terminal: false,
            tainted: false,
        });
        Some(BoundSlot {
            id: idx + 1,
            slot_gen,
            frames,
            queued,
        })
    }

    pub(super) fn release_slot_owned(&mut self, id: usize, slot_gen: u64) {
        let slot = &mut self.lanes[id - 1];
        if !slot.as_ref().is_some_and(|lane| lane.slot_gen == slot_gen) {
            return;
        }
        let lane = slot.take().unwrap();
        self.active_lanes -= 1;
        let bit = 1u128 << (id - 1);
        self.in_use &= !bit;
        if lane.tainted || lane.awaiting_terminal {
            self.tainted |= bit;
        }
    }

    pub(super) fn clear_lanes(&mut self) {
        self.lanes.fill_with(|| None);
        self.active_lanes = 0;
        self.in_use = 0;
    }

    pub(super) fn placement(&self, permits: usize, scope: Option<&pool::Scope>) -> HubPlacement {
        if self.closed || self.tainted != 0 {
            return HubPlacement::default();
        }
        let capacity = permits.min(self.free().count_ones() as usize);
        let affinity = scope.filter(|_| capacity > 0).map_or(0, |scope| {
            self.lanes
                .iter()
                .flatten()
                .filter(|l| l.policy == scope.policy)
                .map(|l| scope.affinity(l.identity, l.hint))
                .fold(self.anchors.affinity(scope), u8::max)
        });
        HubPlacement { capacity, affinity }
    }
}
