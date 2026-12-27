use super::super::*;
use crate::runtime_settings::current;
use crate::urp_spine::cache::RESTING;
use history::{Digest, ProjectedBase, SendPlan, Tip};
use mux::Hub;
use std::sync::Weak;
use std::sync::atomic::AtomicUsize;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};
use tokio::time::Instant;

pub(super) const MAX_ROUTES: usize = 1024;
/// Sending less than this again costs next to nothing.
const CHEAP_RESEND_BYTES: usize = 64 * 1024;
/// How many connections a Channel may open at once although an existing one
/// could serve the turn, and how long it takes to earn another one.
const EXPANSION_BURST: u32 = 16;
const EXPANSION_INTERVAL: Duration = Duration::from_millis(250);
const MAX_ANCHOR_ID: usize = 512;
pub(in crate::upstream_websocket) const LARGE_COLD_FRAME: usize = 256 * 1024;

pub(in crate::upstream_websocket) type Socket = Box<dyn ResponsesWsSession>;

#[derive(Clone, Copy)]
pub(in crate::upstream_websocket) struct Scope {
    pub route: Digest,
    pub parent_route: Digest,
    pub static_route: Digest,
    pub has_dynamic_affinity: bool,
    pub generation: u64,
    pub identity: Option<Digest>,
    pub hint: Option<Digest>,
    pub policy: Digest,
}

impl Scope {
    pub fn matches_hint(&self, hint: Option<Digest>) -> bool {
        self.hint.is_some() && self.hint == hint
    }

    pub fn affinity(&self, identity: Option<Digest>, hint: Option<Digest>) -> u8 {
        if self.identity.is_some() && self.identity == identity {
            1 + u8::from(self.matches_hint(hint))
        } else {
            0
        }
    }
}

pub(in crate::upstream_websocket) fn is_cheap_to_lose(
    cached_bytes: usize,
    used: Instant,
    now: Instant,
) -> bool {
    cached_bytes < CHEAP_RESEND_BYTES || now.saturating_duration_since(used) > RESTING
}

pub(in crate::upstream_websocket) struct Anchor {
    _memory: ByteCharge,
    pub id: String,
    pub public: String,
    pub policy: Digest,
    pub tip: Tip,
    pub cached_bytes: usize,
}

impl Anchor {
    pub fn new(id: &str, public: &str, policy: Digest, tip: Tip) -> Option<Arc<Self>> {
        if id.is_empty() || id.len() > MAX_ANCHOR_ID {
            return None;
        }
        let memory = history::reserve(size_of::<Self>() + id.len() + public.len())?;
        Some(Arc::new(Self {
            id: id.to_owned(),
            public: public.to_owned(),
            policy,
            cached_bytes: tip.cached_bytes,
            tip,
            _memory: memory,
        }))
    }
}

/// A physical socket is either owned by one stream, or by the mux driver.
/// Neither socket count nor the number of waiting requests can grow on a miss.
pub(in crate::upstream_websocket) struct Lease {
    pool: Weak<WsPool>,
    pub scope: Scope,
    pub anchor: Option<Arc<Anchor>>,
    /// The hub lane and generation caching this lane's last response.
    pub held: Option<(usize, u64)>,
    pub turn_state: Option<String>,
    pub reusable: bool,
    pub hub: Option<Arc<Hub>>,
    pub stream: Option<mux::Registration>,
    pub born: Instant,
    _physical: Option<OwnedSemaphorePermit>,
    _pin: Option<mux::HubPin>,
}

impl Lease {
    pub(super) fn mux(
        pool: Weak<WsPool>,
        scope: Scope,
        hub: Arc<Hub>,
        stream: mux::Registration,
    ) -> Self {
        let born = hub.born;
        // Only identified lanes continue on the same hub, as with published anchors.
        let pin = scope.identity.map(|_| hub.pin());
        Self {
            pool,
            scope,
            born,
            hub: Some(hub),
            stream: Some(stream),
            anchor: None,
            held: None,
            turn_state: None,
            reusable: false,
            _physical: None,
            _pin: pin,
        }
    }

    pub(super) fn single(
        pool: Weak<WsPool>,
        scope: Scope,
        born: Instant,
        permit: OwnedSemaphorePermit,
    ) -> Self {
        Self {
            pool,
            scope,
            born,
            hub: None,
            stream: None,
            anchor: None,
            held: None,
            turn_state: None,
            reusable: false,
            _physical: Some(permit),
            _pin: None,
        }
    }

    pub fn publish(&mut self, anchor: Option<Arc<Anchor>>, options: ResponsesOptions, holds: bool) {
        if let (Some(hub), Some(stream)) = (&self.hub, &self.stream) {
            let slot = stream.slot();
            if holds {
                let cached_bytes = anchor.as_ref().map_or(0, |a| a.cached_bytes);
                let visible = anchor
                    .as_ref()
                    .filter(|_| options.forks() || options.auto_prefix)
                    .cloned();
                hub.record_response(slot, &self.scope, visible, self.held, cached_bytes);
            } else {
                hub.forget_response(slot);
            }
            self.held = holds.then_some(slot);
        }
        self.anchor = anchor;
    }

    /// Whether the upstream lane still caches this lane's last response. Only a
    /// shared hub can lose it, when another turn reuses that lane.
    pub fn holds_parent(&self) -> bool {
        match &self.hub {
            Some(hub) => self.held.is_some_and(|slot| hub.holds_response(slot)),
            None => true,
        }
    }

    /// Whether this turn continues a response on another lane of its hub.
    pub fn is_fork(&self) -> bool {
        let lane = self.stream.as_ref().map(mux::Registration::id);
        self.held
            .zip(lane)
            .is_some_and(|((parent, _), lane)| parent != lane)
    }

    pub fn unpublish(&mut self, identity: Digest, public: &str) {
        if let Some(hub) = &self.hub {
            hub.unpublish_anchor(Some(identity), public);
        }
    }

    /// Returns the active `stream_id` slot to the shared `Hub` while keeping
    /// the lane pinned to `self.hub` for future continuations.
    pub fn release_slot(&mut self) {
        self.stream = None;
    }

    pub fn park(self, socket: Socket) {
        let Some(pool) = self.pool.upgrade() else {
            return;
        };
        if self.scope.identity.is_none() || self.hub.is_some() {
            return;
        }
        let settings = current();
        let until = (self.born + Duration::from_secs(settings.responses_pool_max_age_secs as u64))
            .min(
                Instant::now()
                    + Duration::from_secs(settings.responses_pool_session_ttl_secs as u64),
            );
        if until <= Instant::now() {
            return;
        }
        let scope = self.scope;
        pool.park(scope, until, IdleSocket::Bound(socket, Box::new(self)));
    }
}

pub(in crate::upstream_websocket) enum IdleSocket {
    Ready(Socket, OwnedSemaphorePermit, Instant),
    Bound(Socket, Box<Lease>),
}

pub(super) struct Idle {
    pub(super) scope: Scope,
    pub(super) parked: Instant,
    pub(super) until: Instant,
    pub(super) ready: bool,
    pub(super) anchor: Option<Arc<Anchor>>,
    pub(super) acquire: oneshot::Sender<oneshot::Sender<IdleSocket>>,
}

impl Idle {
    /// Whether a new conversation takes this socket before it opens another.
    pub(super) fn is_expendable(&self, now: Instant) -> bool {
        self.anchor
            .as_ref()
            .is_none_or(|a| !a.tip.ongoing || is_cheap_to_lose(a.cached_bytes, self.parked, now))
    }
}

pub(super) type UpgradeResult = Option<Result<(), super::super::connect::DialError>>;

pub(in crate::upstream_websocket) enum Cold {
    Leader(Arc<watch::Sender<UpgradeResult>>),
    Joining(watch::Receiver<UpgradeResult>),
}

pub(super) struct Flight {
    pub(super) leader: Weak<watch::Sender<UpgradeResult>>,
    pub(super) seats: usize,
}

// No Arc<WsPool> here: idle workers must not keep a node or credentials alive.
pub(super) struct Recipe {
    pub(super) base_url: String,
    pub(super) headers: Vec<(String, String)>,
    pub(super) egress: crate::egress::Egress,
    pub(super) timeout_ms: u64,
    pub(super) channel_id: String,
}

impl Recipe {
    /// Spares use only the Channel's static endpoint and headers. Any request
    /// whose static route matches can adopt one, and no spare carries one
    /// client's forwarded headers.
    pub(super) fn new(target: &UpstreamWsTarget) -> Self {
        Self {
            base_url: target.static_base_url.clone(),
            headers: target.static_headers.clone(),
            egress: target.egress.clone(),
            timeout_ms: target.timeout_ms,
            channel_id: target.channel_id.clone(),
        }
    }
}

pub(super) struct Warm {
    pub(super) floor: Arc<AtomicUsize>,
    pub(super) channel_id: String,
    pub(super) wake: Arc<tokio::sync::Notify>,
    pub(super) stop: watch::Sender<bool>,
}

#[derive(Clone, Copy)]
pub(in crate::upstream_websocket) enum AttachMode {
    Single,
    Mux {
        options: ResponsesOptions,
        cold_frame_bytes: usize,
    },
}

/// How a checkout may use the route's pooled sockets.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::upstream_websocket) enum CheckoutMode {
    /// A `stream_id` slot on a shared hub, or a ready socket started as one.
    SharedMux,
    /// Only a never-used ready socket, owned 1:1 by one downstream connection
    /// and never parked again. Warm-floor accounting is unchanged.
    DedicatedPreserve,
    /// A bound continuation or a ready socket used by one lane at a time.
    Single,
}

#[derive(Default)]
pub(in crate::upstream_websocket) struct ContinuationQuery<'a> {
    pub history: Option<&'a History>,
    pub previous: Option<&'a str>,
    pub wait: Option<Duration>,
    pub cold_frame_bytes: usize,
}

pub(in crate::upstream_websocket) struct ParentMatch {
    pub anchor: Arc<Anchor>,
    pub plan: SendPlan,
    pub projected_base: Option<ProjectedBase>,
    pub slot: Option<(usize, u64)>,
    pub matched_hint: bool,
}

impl ParentMatch {
    pub fn explicit(anchor: &Arc<Anchor>, matched: history::ExplicitMatch) -> Self {
        Self {
            anchor: anchor.clone(),
            plan: SendPlan::Suffix {
                parent_id: anchor.id.clone(),
                offset: matched.offset,
            },
            projected_base: matched.projected_base,
            slot: None,
            matched_hint: false,
        }
    }

    pub fn auto(anchor: &Arc<Anchor>, history: &History) -> Option<Self> {
        let plan = history.tail(&anchor.tip, &anchor.id)?;
        Some(Self {
            anchor: anchor.clone(),
            plan,
            projected_base: None,
            slot: None,
            matched_hint: false,
        })
    }

    pub fn rank(&self, history: &History) -> (usize, bool) {
        (
            self.plan.reused_items(history.basis.input.len),
            self.matched_hint,
        )
    }

    pub fn parent_slot(&self, reuse_slot: bool) -> Option<mux::ParentSlot> {
        Some(mux::ParentSlot {
            slot: self.slot?,
            reuse_slot,
        })
    }
}

pub(in crate::upstream_websocket) struct Checkout {
    pub socket: Socket,
    pub lease: Lease,
    pub parent: Option<ParentMatch>,
    pub path: &'static str,
}

#[derive(Default)]
pub(super) struct Book {
    pub(super) idle: VecDeque<Idle>,
    pub(super) channels: HashMap<String, (Weak<Semaphore>, usize)>,
    pub(super) filling: HashMap<Digest, usize>,
    /// In-flight `IdleSocket::Ready` handoffs between `idle.remove` and `attach`
    /// so `ensure_floor` does not over-dial while a warm socket becomes a `Hub`.
    pub(super) handoffs: HashMap<Digest, usize>,
    pub(super) dials: HashMap<Digest, Flight>,
    pub(super) hubs: Vec<Arc<Hub>>,
    pub(super) warm: HashMap<Digest, Warm>,
    pub(super) backoff: HashMap<Digest, (Instant, u32)>,
    pub(super) single_only: HashMap<Digest, Instant>,
    /// Static routes whose upstream continues a response only on its own lane.
    pub(super) fork_refusals: HashMap<Digest, Instant>,
    /// When the latest dial of a Channel would have been due at the steady pace.
    dial_pace: HashMap<String, Instant>,
    pub(super) active_routes: Option<(HashSet<Digest>, HashSet<Digest>)>,
}

impl Book {
    pub(super) fn is_route_active(
        &self,
        route: Digest,
        static_route: Digest,
        _has_dynamic_affinity: bool,
    ) -> bool {
        let Some((exact, static_set)) = &self.active_routes else {
            return true;
        };
        exact.contains(&route) || static_set.contains(&static_route)
    }

    pub(super) fn succeeded(&mut self, route: Digest) {
        self.backoff.remove(&route);
    }

    pub(super) fn failed(&mut self, route: Digest) {
        let now = Instant::now();
        let attempt = match self.backoff.get(&route) {
            Some((until, _)) if *until > now => return,
            Some((_, n)) => (n + 1).min(6),
            None if self.backoff.len() < MAX_ROUTES => 0,
            None => return,
        };
        let delay = Duration::from_secs((1u64 << attempt).min(60));
        self.backoff.insert(route, (now + delay, attempt));
    }

    fn channel_floor(&self, channel: &str) -> usize {
        self.warm
            .values()
            .filter(|w| w.channel_id == channel)
            .map(|w| w.floor.load(Ordering::Relaxed))
            .sum()
    }

    pub(super) fn permit(
        &mut self,
        channel: &str,
        warm_floor: usize,
    ) -> Option<OwnedSemaphorePermit> {
        let desired = current()
            .responses_pool_channel_connections
            .max(warm_floor)
            .max(self.channel_floor(channel));
        let slots = match self.channels.get_mut(channel) {
            Some((weak, prev_limit)) if weak.strong_count() > 0 => {
                let slots = weak.upgrade().unwrap();
                if desired > *prev_limit {
                    slots.add_permits(desired - *prev_limit);
                    *prev_limit = desired;
                }
                slots
            }
            _ => {
                if self.channels.len() >= MAX_ROUTES {
                    self.channels.retain(|_, (w, _)| w.strong_count() != 0);
                    if self.channels.len() >= MAX_ROUTES {
                        return None;
                    }
                }
                let slots = Arc::new(Semaphore::new(desired));
                self.channels
                    .insert(channel.to_owned(), (Arc::downgrade(&slots), desired));
                slots
            }
        };
        let permit = slots.try_acquire_owned().ok()?;
        let now = Instant::now();
        let due = self.dial_pace.entry(channel.to_owned()).or_insert(now);
        // Dials that no connection could spare never run up a debt.
        *due =
            ((*due).max(now) + EXPANSION_INTERVAL).min(now + EXPANSION_INTERVAL * EXPANSION_BURST);
        Some(permit)
    }

    /// Whether the Channel can open a connection that the turn could do without.
    pub(super) fn may_expand(&self, channel: &str, warm_floor: usize) -> bool {
        let limit = Instant::now() + EXPANSION_INTERVAL * (EXPANSION_BURST - 1);
        self.dial_pace.get(channel).is_none_or(|due| *due <= limit)
            && self.has_channel_headroom(channel, warm_floor)
    }

    fn has_channel_headroom(&self, channel: &str, warm_floor: usize) -> bool {
        let desired = current()
            .responses_pool_channel_connections
            .max(warm_floor)
            .max(self.channel_floor(channel));
        match self.channels.get(channel) {
            Some((weak, prev_limit)) if weak.strong_count() > 0 => {
                let slots = weak.upgrade().unwrap();
                slots.available_permits() + desired.saturating_sub(*prev_limit) > 0
            }
            _ => desired > 0,
        }
    }

    pub(super) fn total_warm_floor(&self) -> usize {
        self.warm
            .values()
            .map(|w| w.floor.load(Ordering::Relaxed))
            .sum()
    }

    pub(super) fn live_hub_count(&self, route: Digest, max_age: Duration) -> usize {
        self.hubs
            .iter()
            .filter(|h| h.can_accept(route, max_age))
            .count()
    }

    pub(super) fn handoff_count(&self, route: Digest) -> usize {
        self.handoffs.get(&route).copied().unwrap_or_default()
    }

    /// Pack small frames, but keep large cold writes away from active lanes
    /// sharing the same physical writer. A ready socket is itself idle.
    /// Without `allow_spill`, neither a busy hub counts nor one that would
    /// lose an ongoing conversation.
    pub(super) fn pick_mux_hub(
        &self,
        scope: &Scope,
        cold_frame_bytes: usize,
        ready: bool,
        allow_spill: bool,
    ) -> Option<&Arc<Hub>> {
        let large = cold_frame_bytes > LARGE_COLD_FRAME;
        if large && ready {
            return None;
        }
        let age = Duration::from_secs(current().responses_pool_max_age_secs as u64);
        self.hubs
            .iter()
            .filter(|hub| hub.can_accept(scope.route, age))
            .filter_map(|hub| {
                let placement = hub.placement(if large { None } else { Some(scope) });
                let permits = placement.permits;
                let idle = permits == hub.max_active();
                // A lane that an agent left behind is as good as an empty one.
                let loss = placement.loss?.max(mux::Loss::PastCall);
                let hurts = loss == mux::Loss::Much;
                let rank = if permits == 0 || (!allow_spill && (hurts || large && !idle)) {
                    return None;
                } else if large {
                    (0, hub.max_active() - permits)
                } else if placement.affinity > 0 {
                    (2 - placement.affinity, permits)
                } else if permits > mux::headroom(hub.max_active()) || idle {
                    (2, permits)
                } else if allow_spill {
                    (3, hub.max_active() - permits)
                } else {
                    return None;
                };
                Some(((loss, rank), hub))
            })
            .min_by_key(|(rank, _)| *rank)
            .map(|(_, hub)| hub)
    }

    pub(super) fn prune(&mut self) {
        let now = Instant::now();
        self.idle
            .retain(|s| s.until > now && !s.acquire.is_closed());
        let max_idle = current()
            .responses_pool_max_idle
            .max(self.total_warm_floor());
        let mut free = max_idle.saturating_sub(self.idle.len());
        self.hubs.retain(|hub| {
            if hub.send_closed() {
                return false;
            }
            if hub.is_retiring() && hub.active_lanes() == 0 {
                hub.close();
                return false;
            }
            if hub.active_lanes() > 0 || Arc::strong_count(hub) > 1 {
                return true;
            }
            if free == 0 {
                hub.close();
                return false;
            }
            free -= 1;
            true
        });
        self.backoff
            .retain(|_, (until, _)| *until + Duration::from_secs(60) > now);
        self.single_only.retain(|_, until| *until > now);
        self.fork_refusals.retain(|_, until| *until > now);
        self.dial_pace.retain(|_, due| *due > now);
    }
}
