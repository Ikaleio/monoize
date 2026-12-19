use super::super::*;
use crate::runtime_settings::current;
use history::{Digest, ProjectedBase, Tip};
use mux::Hub;
use std::sync::Weak;
use std::sync::atomic::AtomicUsize;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};
use tokio::time::Instant;

pub(super) const MAX_ROUTES: usize = 1024;
const MAX_ANCHOR_ID: usize = 512;
const CONTINUATION_HEADROOM: usize = mux::MAX_ACTIVE - mux::FRESH_SOFT_MAX;

pub(in crate::upstream_websocket) type Socket = Box<dyn ResponsesWsSession>;

#[derive(Clone, Copy)]
pub(in crate::upstream_websocket) struct Scope {
    pub route: Digest,
    pub static_route: Digest,
    pub has_dynamic_affinity: bool,
    pub generation: u64,
    pub identity: Option<Digest>,
    pub policy: Digest,
}

pub(in crate::upstream_websocket) struct Anchor {
    _memory: ByteCharge,
    pub id: String,
    pub public: String,
    pub policy: Digest,
    pub tip: Tip,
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

    /// Records this turn's outcome on the lane. `holds` says whether the lane
    /// now caches a continuable response; `anchor`, when `fork` is set, makes
    /// it resolvable by other lanes on the hub.
    pub fn publish(&mut self, anchor: Option<Arc<Anchor>>, fork: bool, holds: bool) {
        if let (Some(hub), Some(stream)) = (&self.hub, &self.stream) {
            let slot = stream.slot();
            if holds {
                let visible = anchor.as_ref().filter(|_| fork).cloned();
                hub.record_response(slot, self.scope.identity, visible, self.held);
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
    pub(super) until: Instant,
    pub(super) ready: bool,
    pub(super) tip: Option<Tip>,
    pub(super) acquire: oneshot::Sender<oneshot::Sender<IdleSocket>>,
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
    pub(super) proxy: Option<String>,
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
            proxy: target.proxy.clone(),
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
    Mux { fork: bool },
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
}

pub(in crate::upstream_websocket) type ParentMatch = (Arc<Anchor>, usize, Option<ProjectedBase>);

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
        slots.try_acquire_owned().ok()
    }

    pub(super) fn has_channel_headroom(&self, channel: &str, warm_floor: usize) -> bool {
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

    /// Balances fresh turns across least-loaded compatible hubs while reserving
    /// `CONTINUATION_HEADROOM` slots per hub for returning continuations/forks
    /// and capping distinct active fork-capable identities at
    /// `FORK_IDENTITIES_SOFT_MAX` (2). Spills beyond soft caps only when
    /// `allow_spill` is true.
    pub(super) fn pick_mux_hub(
        &self,
        route: Digest,
        identity: Option<Digest>,
        fork: bool,
        allow_spill: bool,
    ) -> Option<&Arc<Hub>> {
        let age = Duration::from_secs(current().responses_pool_max_age_secs as u64);
        let mut best_owner: Option<(&Arc<Hub>, usize)> = None;
        let mut best_headroom: Option<(&Arc<Hub>, usize)> = None;
        let mut best_spill: Option<(&Arc<Hub>, usize)> = None;
        for hub in self.hubs.iter().filter(|h| h.can_accept(route, age)) {
            let p = hub.placement(identity, fork);
            let cap = p.capacity;
            if cap == 0 {
                continue;
            }
            if p.is_owner
                && (fork || cap > CONTINUATION_HEADROOM)
                && best_owner.is_none_or(|(_, c)| cap > c)
            {
                best_owner = Some((hub, cap));
            }
            if cap > CONTINUATION_HEADROOM && !p.fork_identities_full {
                if best_headroom.is_none_or(|(_, c)| cap > c) {
                    best_headroom = Some((hub, cap));
                }
            } else if allow_spill && best_spill.is_none_or(|(_, c)| cap > c) {
                best_spill = Some((hub, cap));
            }
        }
        best_owner
            .or(best_headroom)
            .or(best_spill)
            .map(|(hub, _)| hub)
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
    }
}
