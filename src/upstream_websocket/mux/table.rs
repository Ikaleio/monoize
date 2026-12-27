use super::super::*;
use super::ParentSlot;
use super::scheduler::{HubPlacement, Table};
use event::UpstreamEventLifecycle;
use history::Digest;
use pool::{Anchor, ParentMatch};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};
use tokio::time::Instant;

pub(super) static QUEUED: AtomicUsize = AtomicUsize::new(0);

pub(super) const CMD_PENDING: u8 = 0;
pub(super) const CMD_WRITING: u8 = 1;
pub(super) const CMD_CANCELLED: u8 = 2;

/// An upstream that loses one parent can still know the next one.
const MAX_REFUSED_FORKS: usize = 3;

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
    pub(super) slot_gen: u64,
    pub(super) inbox: Option<mpsc::Sender<Packet>>,
    pub(super) queued: Arc<AtomicUsize>,
    pub(super) budget: usize,
    pub(super) identity: Option<Digest>,
    pub(super) hint: Option<Digest>,
    pub(super) policy: Digest,
    /// The response on another lane that this turn continues, until the
    /// upstream loaded it.
    pub(super) forked_from: Option<(usize, u64)>,
    /// A write or steering successor still awaits its upstream terminal.
    pub(super) awaiting_terminal: bool,
    pub(super) tainted: bool,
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

pub(in crate::upstream_websocket) struct Command {
    pub(super) stream_id: usize,
    pub(super) slot_gen: u64,
    pub(super) is_create: bool,
    pub(super) text: String,
    pub(super) write_timeout: Duration,
    pub(super) state: Arc<AtomicU8>,
    pub(super) sent: oneshot::Sender<Result<(), String>>,
    pub(super) _credit: ByteCharge,
}

pub(super) fn soft_turns_limit(max_turns: usize) -> u64 {
    let max_turns = max_turns as u64;
    let headroom = (max_turns / 5).clamp(1, 64);
    max_turns.saturating_sub(headroom).max(1)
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
    /// Forks in a row that the upstream refused.
    refused_forks: AtomicUsize,
    empty: tokio::sync::Notify,
    table: Mutex<Table>,
    turns: Arc<Semaphore>,
    pub(super) max_named: usize,
    pub(super) max_active: usize,
}

impl HubCore {
    pub(super) fn new(route: Digest, born: Instant, options: ResponsesOptions) -> Arc<Self> {
        let max_named = usize::from(options.max_named_streams);
        let max_active = usize::from(options.max_active_streams);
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
            refused_forks: AtomicUsize::new(0),
            empty: tokio::sync::Notify::new(),
            table: Mutex::new(Table::new(max_named)),
            turns: Arc::new(Semaphore::new(max_active)),
            max_named,
            max_active,
        })
    }

    pub(super) fn pin(&self) {
        self.pins.fetch_add(1, Ordering::AcqRel);
    }

    pub(super) fn unpin(&self) {
        self.pins.fetch_sub(1, Ordering::AcqRel);
    }

    /// Counts a fork that the upstream refused. True once that is no accident.
    pub(super) fn refuse_fork(&self) -> bool {
        self.refused_forks.fetch_add(1, Ordering::Relaxed) + 1 >= MAX_REFUSED_FORKS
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

    pub(super) fn placement(&self, send_closed: bool, scope: Option<&pool::Scope>) -> HubPlacement {
        if send_closed || self.is_closed() || self.is_retiring() {
            return HubPlacement::default();
        }
        self.table
            .lock()
            .unwrap()
            .placement(self.turns.available_permits(), scope)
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

    pub(super) fn bind_slot(
        &self,
        scope: &pool::Scope,
        parent: Option<ParentSlot>,
        evict: bool,
    ) -> Option<BoundSlot> {
        let mut table = self.table.lock().unwrap();
        let bound = table.bind_slot(scope, parent, evict)?;
        self.publish_mirrors(&table);
        Some(bound)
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

    pub(super) fn record_response(
        &self,
        slot: (usize, u64),
        scope: &pool::Scope,
        anchor: Option<Arc<Anchor>>,
        parent: Option<(usize, u64)>,
        cached_bytes: usize,
    ) {
        let mut table = self.table.lock().unwrap();
        if !table.closed {
            table
                .anchors
                .record(slot, scope, anchor, parent, cached_bytes);
        }
    }

    pub(super) fn forget_response(&self, slot: (usize, u64)) {
        self.table.lock().unwrap().anchors.forget(slot);
    }

    pub(super) fn holds_response(&self, slot: (usize, u64)) -> bool {
        let table = self.table.lock().unwrap();
        !table.closed && table.anchors.holds(slot)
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
        scope: &pool::Scope,
        exclusive: bool,
    ) -> Option<ParentMatch> {
        let table = self.table.lock().unwrap();
        if table.closed {
            return None;
        }
        let eligible = if exclusive { table.free() } else { u128::MAX };
        table.anchors.resolve(history, previous, scope, eligible)
    }

    pub(super) fn accept_command(&self, cmd: &Command) -> bool {
        let mut table = self.table.lock().unwrap();
        table
            .lanes
            .get_mut(cmd.stream_id.wrapping_sub(1))
            .and_then(Option::as_mut)
            .is_some_and(|lane| {
                if lane.slot_gen == cmd.slot_gen && !lane.tainted && cmd.begin_write() {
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
        // `response.created` can still come before the parent is loaded.
        let started = lifecycle == UpstreamEventLifecycle::Midstream;
        if (started || lifecycle == UpstreamEventLifecycle::Terminal)
            && table.release_parent(id)
            && started
        {
            self.refused_forks.store(0, Ordering::Relaxed);
        }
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
            table.tainted |= 1u128 << (id - 1);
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
        table.next_gen > 1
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

    pub(super) fn on_idle_phase1(&self) -> IdlePhase1 {
        let mut table = self.table.lock().unwrap();
        if table.active_lanes != 0 {
            return IdlePhase1::Active;
        }
        if table.closed || self.is_retiring() {
            table.closed = true;
            self.publish_mirrors(&table);
            return IdlePhase1::CloseNow;
        }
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
