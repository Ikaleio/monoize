use super::super::*;
use super::anchors::{AnchorIndex, match_best_tail, match_explicit};
use event::UpstreamEventLifecycle;
use history::{Digest, ProjectedBase};
use pool::Anchor;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};
use tokio::time::Instant;

pub(in crate::upstream_websocket) const MAX_ACTIVE: usize = 32;
/// Fresh (non-continuation) turns stop filling a shared hub at 16/32 so every
/// hub keeps 16 headroom slots reserved for returning continuations and 16-way forks.
pub(in crate::upstream_websocket) const FRESH_SOFT_MAX: usize = 16;
/// Cap distinct fork-capable client identities per 32-slot hub at 2 so two
/// clients launching 16 concurrent forked lanes fit 32/32 without hub saturation.
const FORK_IDENTITIES_SOFT_MAX: usize = 2;
pub(super) const MAX_NAMES: usize = 32;
pub(super) static QUEUED: AtomicUsize = AtomicUsize::new(0);

pub(super) const CMD_PENDING: u8 = 0;
pub(super) const CMD_WRITING: u8 = 1;
pub(super) const CMD_CANCELLED: u8 = 2;

pub(super) enum Packet {
    Frame {
        text: String,
        hot_kind: Option<&'static str>,
        parsed: Option<Box<Value>>,
        charge: u32,
    },
    Overflow,
}

pub(super) struct Lane {
    slot_gen: u64,
    inbox: Option<mpsc::Sender<Packet>>,
    queued: Arc<AtomicUsize>,
    budget: usize,
    identity: Option<Digest>,
    /// True once bytes for this generation have been handed to the wire (or a
    /// steering successor started) and no upstream terminal has been confirmed yet.
    awaiting_terminal: bool,
    /// True if slow-consumer overflow or receiver close detached this slot.
    tainted: bool,
}

pub(super) struct DeliveryInput {
    pub(super) id: usize,
    pub(super) lifecycle: UpstreamEventLifecycle,
    pub(super) text: String,
    pub(super) hot_kind: Option<&'static str>,
    pub(super) value: Option<Value>,
    pub(super) shared_limit: usize,
}

pub(super) struct BoundSlot {
    pub(super) id: usize,
    pub(super) slot_gen: u64,
    pub(super) frames: mpsc::Receiver<Packet>,
    pub(super) queued: Arc<AtomicUsize>,
}

pub(super) enum EmptyDecision {
    Active,
    Close,
    Idle { has_sessions: bool },
}

pub(super) enum IdlePhase1 {
    Active,
    CloseNow,
    CheckPool,
}

impl Lane {
    fn build_delivery_packet(&self, inbox: &mpsc::Sender<Packet>, input: DeliveryInput) -> Packet {
        let DeliveryInput {
            id,
            text,
            hot_kind,
            value,
            shared_limit,
            ..
        } = input;
        let reserve = |size: usize| -> Option<u32> {
            let total = size.checked_add(size_of::<Packet>())?;
            let charge = u32::try_from(total).ok()?;
            if !try_reserve_budget(&self.queued, total, self.budget) {
                return None;
            }
            if !try_reserve_budget(&QUEUED, total, shared_limit) {
                self.queued.fetch_sub(total, Ordering::Relaxed);
                return None;
            }
            Some(charge)
        };
        // Fast path: keep original compact text alongside an already-parsed Value
        // when available (or `None` + `hot_kind` for zero-DOM mid-stream deltas).
        if let Some(value) = value
            && inbox.capacity() == inbox.max_capacity()
            && let Some(charge) = reserve(text.len().saturating_add(resident_value(&value)))
        {
            return Packet::Frame {
                text,
                hot_kind: None,
                parsed: Some(Box::new(value)),
                charge,
            };
        }
        let text_len = text.len();
        if let Some(charge) = reserve(text_len) {
            return Packet::Frame {
                text,
                hot_kind,
                parsed: None,
                charge,
            };
        }
        metrics::counter!("monoize_responses_ws_slow_streams_total").increment(1);
        tracing::warn!(
            stream_id = id,
            frame_bytes = text_len,
            lane_queued = self.queued.load(Ordering::Relaxed),
            shared_queued = QUEUED.load(Ordering::Relaxed),
            "Responses WebSocket receive queue full"
        );
        Packet::Overflow
    }
}

pub(super) struct Command {
    pub(super) stream_id: usize,
    pub(super) slot_gen: u64,
    pub(super) is_create: bool,
    pub(super) text: String,
    pub(super) write_timeout: Duration,
    pub(super) state: Arc<AtomicU8>,
    pub(super) sent: oneshot::Sender<Result<(), String>>,
    pub(super) _credit: ByteCharge,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum MultiplexUsage {
    #[default]
    Unused,
    Single,
    Multiple,
}

struct AdmissionSnapshot {
    capacity: usize,
    is_owner: bool,
    fork_identities_at_cap: bool,
}

pub(super) struct Table {
    /// Reusable 32-slot bitmask (`stream_id` "1".."32") with round-robin cursor
    /// so freed slots cool down before reuse without burning monotonic ids.
    in_use: u32,
    /// Permanently quarantined `stream_id` bitmask: slots whose consumer ended
    /// before upstream confirmed a terminal event can NEVER be reused on this Hub.
    tainted: u32,
    next_gen: u64,
    cursor: u8,
    active_lanes: u8,
    usage: MultiplexUsage,
    lanes: [Option<Lane>; MAX_NAMES],
    /// Idle continuation anchors live here, decoupled from active generating slots.
    anchors: AnchorIndex,
    closed: bool,
}

impl Default for Table {
    fn default() -> Self {
        Self {
            in_use: 0,
            tainted: 0,
            next_gen: 0,
            cursor: 0,
            active_lanes: 0,
            usage: MultiplexUsage::Unused,
            lanes: std::array::from_fn(|_| None),
            anchors: AnchorIndex::default(),
            closed: false,
        }
    }
}

impl Table {
    fn alloc_slot(&mut self) -> Option<(usize, u64)> {
        let blocked = self.in_use | self.tainted;
        let start = usize::from(self.cursor);
        for offset in 0..MAX_NAMES {
            let idx = (start + offset) % MAX_NAMES;
            let bit = 1u32 << idx;
            if (blocked & bit) == 0 {
                self.in_use |= bit;
                self.cursor = ((idx + 1) % MAX_NAMES) as u8;
                self.next_gen = self.next_gen.wrapping_add(1).max(1);
                self.usage = match self.usage {
                    MultiplexUsage::Unused => MultiplexUsage::Single,
                    MultiplexUsage::Single | MultiplexUsage::Multiple => MultiplexUsage::Multiple,
                };
                return Some((idx + 1, self.next_gen));
            }
        }
        None
    }

    fn insert_lane(&mut self, id: usize, lane: Lane) {
        if let Some(slot) = self.lanes.get_mut(id.wrapping_sub(1)) {
            if slot.is_none() {
                self.active_lanes += 1;
            }
            *slot = Some(lane);
        }
    }

    /// Sole owner of releasing a slot back to `in_use` (or quarantining it into
    /// `tainted` if upstream never confirmed a terminal event for this generation).
    fn release_slot_owned(&mut self, id: usize, slot_gen: u64) {
        let Some(slot) = self.lanes.get_mut(id.wrapping_sub(1)) else {
            return;
        };
        if !slot.as_ref().is_some_and(|lane| lane.slot_gen == slot_gen) {
            return;
        }
        let lane = slot.take().unwrap();
        self.active_lanes = self.active_lanes.saturating_sub(1);
        let bit = 1u32 << (id - 1);
        if lane.tainted || lane.awaiting_terminal {
            self.tainted |= bit;
        } else {
            self.in_use &= !bit;
        }
    }

    fn clear_lanes(&mut self) {
        for slot in &mut self.lanes {
            *slot = None;
        }
        self.active_lanes = 0;
        self.in_use = 0;
    }

    fn publish_anchor(&mut self, identity: Digest, anchor: Arc<Anchor>) {
        if !self.closed {
            self.anchors.publish(identity, anchor);
        }
    }

    /// Counts ONLY currently active generating distinct identities in `self.lanes`
    /// so idle 600s continuation anchors in `anchors` never shrink a
    /// 32-slot hub down to 2 idle users.
    fn fork_identities_at_cap(&self) -> bool {
        let mut seen = [Digest::default(); FORK_IDENTITIES_SOFT_MAX];
        let mut seen_len = 0usize;
        for lane in self.lanes.iter().flatten() {
            let Some(lane_id) = lane.identity else {
                continue;
            };
            if seen[..seen_len].contains(&lane_id) {
                continue;
            }
            seen[seen_len] = lane_id;
            seen_len += 1;
            if seen_len >= FORK_IDENTITIES_SOFT_MAX {
                return true;
            }
        }
        false
    }

    fn evaluate_admission(
        &self,
        available_permits: usize,
        identity: Option<Digest>,
    ) -> AdmissionSnapshot {
        if self.closed {
            return AdmissionSnapshot {
                capacity: 0,
                is_owner: false,
                fork_identities_at_cap: true,
            };
        }
        let capacity = MAX_ACTIVE
            .saturating_sub(usize::from(self.active_lanes))
            .min(available_permits);
        if capacity == 0 {
            return AdmissionSnapshot {
                capacity: 0,
                is_owner: false,
                fork_identities_at_cap: true,
            };
        }
        let is_owner = identity.is_some_and(|id| {
            self.anchors.contains_identity(&id)
                || self.lanes.iter().flatten().any(|l| l.identity == Some(id))
        });
        AdmissionSnapshot {
            capacity,
            is_owner,
            fork_identities_at_cap: self.fork_identities_at_cap(),
        }
    }
}

pub(super) fn soft_turns_limit(max_turns: usize) -> u64 {
    let max_turns = max_turns as u64;
    let headroom = (max_turns / 5).clamp(1, 64);
    max_turns.saturating_sub(headroom).max(1)
}

pub(in crate::upstream_websocket) struct HubPlacement {
    pub capacity: usize,
    pub is_owner: bool,
    pub fork_identities_full: bool,
}

/// Sole authority for `Table` transitions and lock-free atomic mirrors.
/// Callers in `mux/mod.rs` and `mux/driver.rs` never access `Table`, `Lane`,
/// or mirror atomics directly.
pub(super) struct HubCore {
    route: Digest,
    born: Instant,
    confirmed_mux: AtomicBool,
    closed: AtomicBool,
    tainted: AtomicBool,
    active_lanes: AtomicU8,
    dispatched_turns: AtomicU64,
    sent_bytes: AtomicU64,
    // Lanes that keep this hub for their next turn, published anchors or not.
    pins: AtomicUsize,
    empty: tokio::sync::Notify,
    table: Mutex<Table>,
    // Active generating turns consume one of the 32 physical slots.
    turns: Arc<Semaphore>,
}

impl HubCore {
    pub(super) fn new(route: Digest, born: Instant) -> Arc<Self> {
        Arc::new(Self {
            route,
            born,
            confirmed_mux: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            tainted: AtomicBool::new(false),
            active_lanes: AtomicU8::new(0),
            dispatched_turns: AtomicU64::new(0),
            sent_bytes: AtomicU64::new(0),
            pins: AtomicUsize::new(0),
            empty: tokio::sync::Notify::new(),
            table: Mutex::new(Table::default()),
            turns: Arc::new(Semaphore::new(MAX_ACTIVE)),
        })
    }

    pub(super) fn pin(&self) {
        self.pins.fetch_add(1, Ordering::AcqRel);
    }

    pub(super) fn unpin(&self) {
        self.pins.fetch_sub(1, Ordering::AcqRel);
    }

    /// Single atomic mirror publication point for all `Table`-owned state.
    /// Must be called while holding `self.table` after any state transition.
    fn publish_mirrors(&self, table: &Table) {
        self.active_lanes
            .store(table.active_lanes, Ordering::Release);
        if table.tainted != 0 {
            self.tainted.store(true, Ordering::Release);
        }
        if table.closed {
            self.closed.store(true, Ordering::Release);
        }
    }

    pub(super) fn route(&self) -> Digest {
        self.route
    }

    pub(super) fn born(&self) -> Instant {
        self.born
    }

    pub(super) fn is_confirmed_mux(&self) -> bool {
        self.confirmed_mux.load(Ordering::Acquire)
    }

    pub(super) fn mark_confirmed_mux(&self) {
        if !self.confirmed_mux.load(Ordering::Relaxed) {
            self.confirmed_mux.store(true, Ordering::Release);
        }
    }

    pub(super) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    pub(super) fn active_lanes(&self) -> usize {
        usize::from(self.active_lanes.load(Ordering::Acquire))
    }

    pub(super) fn is_retiring(&self) -> bool {
        if self.tainted.load(Ordering::Acquire) {
            return true;
        }
        let limits = crate::runtime_settings::current();
        let max_age = Duration::from_secs(limits.responses_pool_max_age_secs as u64);
        if self.born.elapsed() >= max_age {
            return true;
        }
        let soft_turns = soft_turns_limit(limits.responses_ws_max_turns);
        let soft_bytes = (limits.responses_ws_connection_max_bytes as u64 * 4 / 5).max(1);
        self.dispatched_turns.load(Ordering::Relaxed) >= soft_turns
            || self.sent_bytes.load(Ordering::Relaxed) >= soft_bytes
    }

    pub(super) fn record_sent(&self, wire_bytes: u64, count_turn: bool) {
        if count_turn {
            self.dispatched_turns.fetch_add(1, Ordering::Relaxed);
        }
        self.sent_bytes.fetch_add(wire_bytes, Ordering::Relaxed);
    }

    pub(super) fn empty_notified(&self) -> tokio::sync::futures::Notified<'_> {
        self.empty.notified()
    }

    /// Single shared admission/capacity calculation backing `capacity`,
    /// `placement`, and `has_fresh_room`.
    fn admission_snapshot(&self, send_closed: bool, identity: Option<Digest>) -> AdmissionSnapshot {
        if send_closed || self.is_closed() || self.is_retiring() {
            return AdmissionSnapshot {
                capacity: 0,
                is_owner: false,
                fork_identities_at_cap: true,
            };
        }
        let table = self.table.lock().unwrap();
        table.evaluate_admission(self.turns.available_permits(), identity)
    }

    pub(super) fn capacity(&self, send_closed: bool) -> usize {
        self.admission_snapshot(send_closed, None).capacity
    }

    pub(super) fn placement(
        &self,
        send_closed: bool,
        identity: Option<Digest>,
        check_fork_cap: bool,
    ) -> HubPlacement {
        let snap = self.admission_snapshot(send_closed, identity);
        if snap.capacity == 0 {
            return HubPlacement {
                capacity: 0,
                is_owner: false,
                fork_identities_full: true,
            };
        }
        HubPlacement {
            capacity: snap.capacity,
            is_owner: snap.is_owner,
            fork_identities_full: check_fork_cap
                && !snap.is_owner
                && identity.is_some()
                && snap.fork_identities_at_cap,
        }
    }

    pub(super) fn has_fresh_room(&self, send_closed: bool, fork: bool) -> bool {
        let snap = self.admission_snapshot(send_closed, None);
        snap.capacity > MAX_ACTIVE - FRESH_SOFT_MAX && (!fork || !snap.fork_identities_at_cap)
    }

    pub(super) fn acquire_initial_permit(&self) -> OwnedSemaphorePermit {
        self.turns
            .clone()
            .try_acquire_owned()
            .expect("fresh semaphore has MAX_ACTIVE permits")
    }

    pub(super) fn try_acquire_permit(&self) -> Option<OwnedSemaphorePermit> {
        self.turns.clone().try_acquire_owned().ok()
    }

    pub(super) async fn acquire_permit(
        &self,
        wait: Option<Duration>,
    ) -> Option<OwnedSemaphorePermit> {
        match self.turns.clone().try_acquire_owned() {
            Ok(permit) => Some(permit),
            Err(_) => {
                let limit = wait?;
                timeout(limit, self.turns.clone().acquire_owned())
                    .await
                    .ok()?
                    .ok()
            }
        }
    }

    pub(super) fn bind_slot(&self, identity: Option<Digest>) -> Option<BoundSlot> {
        let mut table = self.table.lock().unwrap();
        if table.closed || table.tainted != 0 {
            return None;
        }
        let (id, slot_gen) = table.alloc_slot()?;
        let budget = crate::runtime_settings::current()
            .responses_ws_queue_max_bytes
            .saturating_add(2 * size_of::<Packet>());
        let channel_cap = (budget / size_of::<Packet>()).clamp(64, 4096);
        let (inbox, frames) = mpsc::channel(channel_cap);
        let queued = Arc::new(AtomicUsize::new(0));
        table.insert_lane(
            id,
            Lane {
                slot_gen,
                inbox: Some(inbox),
                queued: queued.clone(),
                budget,
                identity,
                awaiting_terminal: false,
                tainted: false,
            },
        );
        self.publish_mirrors(&table);
        Some(BoundSlot {
            id,
            slot_gen,
            frames,
            queued,
        })
    }

    /// Sole normal slot releaser path, invoked exclusively by `Registration::drop`.
    pub(super) fn release_slot(&self, id: usize, slot_gen: u64) {
        let is_empty = {
            let mut table = self.table.lock().unwrap();
            table.release_slot_owned(id, slot_gen);
            self.publish_mirrors(&table);
            table.active_lanes == 0
        };
        if is_empty {
            self.empty.notify_one();
        }
    }

    /// Retires this hub from new checkouts without aborting in-flight turns.
    pub(super) fn close(&self) {
        self.turns.close();
        let is_empty = {
            let mut table = self.table.lock().unwrap();
            table.closed = true;
            table.anchors.clear();
            self.publish_mirrors(&table);
            table.active_lanes == 0
        };
        if is_empty {
            self.empty.notify_one();
        }
    }

    /// Final driver teardown once the upstream transport loop exits.
    pub(super) fn shutdown(&self) {
        self.turns.close();
        let mut table = self.table.lock().unwrap();
        table.closed = true;
        table.clear_lanes();
        table.anchors.clear();
        self.publish_mirrors(&table);
    }

    pub(super) fn publish_anchor(&self, identity: Digest, anchor: Arc<Anchor>) {
        if self.is_closed() {
            return;
        }
        self.table.lock().unwrap().publish_anchor(identity, anchor);
    }

    pub(super) fn unpublish_anchor(&self, identity: Digest, public_id: &str) {
        self.table
            .lock()
            .unwrap()
            .anchors
            .remove(identity, public_id);
    }

    pub(super) fn resolve_parent(
        &self,
        history: &History,
        previous: Option<&str>,
        identity: Digest,
        policy: Digest,
        auto: bool,
    ) -> Option<(Arc<Anchor>, usize, Option<ProjectedBase>)> {
        let now = Instant::now();
        let candidates = {
            let mut table = self.table.lock().unwrap();
            if table.closed {
                return None;
            }
            table.anchors.prune(now);
            if let Some(public) = previous {
                let anchor = table.anchors.get_explicit(identity, public, policy)?;
                drop(table);
                return match_explicit(history, anchor);
            }
            if !auto {
                return None;
            }
            table.anchors.collect_for_identity(identity, policy)?
        };
        match_best_tail(history, candidates)
    }

    pub(super) fn accept_command(&self, cmd: &Command) -> bool {
        let mut table = self.table.lock().unwrap();
        !cmd.sent.is_closed()
            && table
                .lanes
                .get_mut(cmd.stream_id.wrapping_sub(1))
                .and_then(Option::as_mut)
                .is_some_and(|lane| {
                    if lane.slot_gen == cmd.slot_gen
                        && !lane.tainted
                        && cmd
                            .state
                            .compare_exchange(
                                CMD_PENDING,
                                CMD_WRITING,
                                Ordering::AcqRel,
                                Ordering::Acquire,
                            )
                            .is_ok()
                    {
                        if cmd.is_create {
                            lane.awaiting_terminal = true;
                        }
                        true
                    } else {
                        false
                    }
                })
    }

    /// Delivers one upstream frame under a single `Table` lock without cloning
    /// channel handles or per-frame semaphore permits. Never releases the slot
    /// bitmask (`Registration::drop` is the sole owner); on slow-consumer overflow
    /// or closed receiver, permanently quarantines the `stream_id` and marks the
    /// Hub retiring via `publish_mirrors`. Returns `true` when closed and empty.
    pub(super) fn deliver_frame(&self, input: DeliveryInput) -> bool {
        let id = input.id;
        let lifecycle = input.lifecycle;
        let mut table = self.table.lock().unwrap();
        let Some(lane) = table
            .lanes
            .get_mut(id.wrapping_sub(1))
            .and_then(Option::as_mut)
        else {
            return table.closed && table.active_lanes == 0;
        };
        match lifecycle {
            UpstreamEventLifecycle::Created => lane.awaiting_terminal = true,
            UpstreamEventLifecycle::Terminal => lane.awaiting_terminal = false,
            UpstreamEventLifecycle::Midstream | UpstreamEventLifecycle::ControlRejection(_) => {}
        }
        let Some(inbox) = lane.inbox.as_ref() else {
            return table.closed && table.active_lanes == 0;
        };
        let packet = lane.build_delivery_packet(inbox, input);
        let overflow = matches!(packet, Packet::Overflow);
        let mut quarantine = false;
        match inbox.try_send(packet) {
            Ok(()) if !overflow => {}
            Ok(()) => {
                lane.inbox = None;
                lane.tainted = true;
                quarantine = true;
            }
            Err(err) => {
                if let Packet::Frame { charge, .. } = err.into_inner() {
                    let n = charge as usize;
                    lane.queued.fetch_sub(n, Ordering::Relaxed);
                    QUEUED.fetch_sub(n, Ordering::Relaxed);
                }
                lane.inbox = None;
                lane.tainted = true;
                quarantine = true;
            }
        }
        if quarantine {
            table.tainted |= 1u32 << (id - 1);
            self.publish_mirrors(&table);
        }
        table.closed && table.active_lanes == 0
    }

    /// Marks the hub closed when an untagged upstream frame arrives. Returns
    /// `true` if the hub has served multiple lanes and must abort immediately.
    pub(super) fn close_on_untagged_frame(&self) -> bool {
        let mut table = self.table.lock().unwrap();
        table.closed = true;
        self.publish_mirrors(&table);
        table.usage == MultiplexUsage::Multiple
    }

    pub(super) fn on_empty_check(&self) -> EmptyDecision {
        let mut table = self.table.lock().unwrap();
        if table.active_lanes != 0 {
            return EmptyDecision::Active;
        }
        if table.closed || self.is_retiring() {
            table.closed = true;
            self.publish_mirrors(&table);
            return EmptyDecision::Close;
        }
        EmptyDecision::Idle {
            has_sessions: !table.anchors.is_empty() || self.pins.load(Ordering::Acquire) != 0,
        }
    }

    pub(super) fn on_idle_phase1(&self, now: Instant) -> IdlePhase1 {
        let mut table = self.table.lock().unwrap();
        if table.active_lanes != 0 {
            return IdlePhase1::Active;
        }
        if table.closed || self.is_retiring() {
            table.closed = true;
            self.publish_mirrors(&table);
            return IdlePhase1::CloseNow;
        }
        table.anchors.prune(now);
        IdlePhase1::CheckPool
    }

    pub(super) fn close_if_still_idle(&self) -> bool {
        let mut table = self.table.lock().unwrap();
        if table.active_lanes != 0 {
            return false;
        }
        table.closed = true;
        self.publish_mirrors(&table);
        true
    }
}

#[inline]
fn try_reserve_budget(counter: &AtomicUsize, n: usize, limit: usize) -> bool {
    counter
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
            used.checked_add(n).filter(|&next| next <= limit)
        })
        .is_ok()
}
