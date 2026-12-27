mod route;
mod warm;

pub(super) use route::{
    Anchor, AttachMode, Checkout, CheckoutMode, Cold, ContinuationQuery, LARGE_COLD_FRAME, Lease,
    ParentMatch, Scope, Socket, is_cheap_to_lose,
};
use route::{Book, Flight, IdleSocket, MAX_ROUTES};

use super::*;
use crate::runtime_settings::current;
use history::Digest;
use mux::Hub;
use std::sync::atomic::AtomicUsize;
use std::sync::{Mutex, Weak};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};
use tokio::time::Instant;

const LIVE_HANDSHAKES: usize = 64;
/// One Channel's share of `LIVE_HANDSHAKES`. Stalled dials to a black-holed
/// Channel cannot hold the whole budget and block every other Channel.
const CHANNEL_HANDSHAKES: usize = LIVE_HANDSHAKES / 4;
/// How long an upstream that refuses forks is not asked again.
const FORK_REFUSAL: Duration = Duration::from_secs(60 * 60);

pub(crate) struct WsPool {
    book: Mutex<Book>,
    revision: watch::Sender<u64>,
    reconcile_rev: watch::Sender<u64>,
    live_handshakes: Semaphore,
    // Outside `Book` so invalidation cannot reset a share that in-flight
    // dials still hold.
    channel_handshakes: Mutex<HashMap<String, Weak<Semaphore>>>,
    prewarm_handshakes: Semaphore,
    live_dials: AtomicUsize,
    live_idle: tokio::sync::Notify,
}

impl Default for WsPool {
    fn default() -> Self {
        Self {
            book: Mutex::default(),
            revision: watch::channel(0).0,
            reconcile_rev: watch::channel(0).0,
            live_handshakes: Semaphore::new(LIVE_HANDSHAKES),
            channel_handshakes: Mutex::default(),
            prewarm_handshakes: Semaphore::new(16),
            live_dials: AtomicUsize::new(0),
            live_idle: tokio::sync::Notify::new(),
        }
    }
}

pub(super) struct LiveDialGuard<'a> {
    pool: &'a WsPool,
    _channel: Option<OwnedSemaphorePermit>,
    _global: Option<tokio::sync::SemaphorePermit<'a>>,
}

impl Drop for LiveDialGuard<'_> {
    fn drop(&mut self) {
        if self.pool.live_dials.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.pool.live_idle.notify_waiters();
        }
    }
}

struct HandoffGuard {
    pool: Arc<WsPool>,
    route: Digest,
    generation: u64,
}

impl Drop for HandoffGuard {
    fn drop(&mut self) {
        let wake = {
            let mut book = self.pool.book.lock().unwrap();
            if self.generation == self.pool.generation() {
                if let Some(n) = book.handoffs.get_mut(&self.route) {
                    *n -= 1;
                    if *n == 0 {
                        book.handoffs.remove(&self.route);
                    }
                }
                book.warm.get(&self.route).map(|w| w.wake.clone())
            } else {
                None
            }
        };
        if let Some(wake) = wake {
            wake.notify_one();
        }
    }
}

enum BookSelection {
    Immediate(Box<Checkout>),
    IdleHandoff(
        oneshot::Receiver<IdleSocket>,
        Option<Box<ParentMatch>>,
        Option<HandoffGuard>,
    ),
    None,
}

impl WsPool {
    pub(super) fn generation(&self) -> u64 {
        *self.revision.borrow()
    }

    pub(super) fn is_route_active(
        &self,
        route: Digest,
        static_route: Digest,
        has_dynamic_affinity: bool,
    ) -> bool {
        self.book
            .lock()
            .unwrap()
            .is_route_active(route, static_route, has_dynamic_affinity)
    }

    /// Retire ALL idle sockets, hubs, and background dials (used on global
    /// WS runtime-settings changes such as `responses_ws_message_max_bytes`
    /// or `responses_pool_channel_connections`).
    pub fn invalidate(&self) {
        let stale = {
            let mut book = self.book.lock().unwrap();
            self.revision
                .send_modify(|version| *version = version.wrapping_add(1));
            for hub in &book.hubs {
                hub.close();
            }
            for warm in book.warm.values() {
                warm.stop.send_replace(true);
            }
            std::mem::take(&mut *book)
        };
        drop(stale);
    }

    pub(super) fn succeeded(&self, route: Digest) {
        self.book.lock().unwrap().succeeded(route);
    }

    pub(super) fn wake(&self, route: Digest) {
        if let Some(warm) = self.book.lock().unwrap().warm.get(&route) {
            warm.wake.notify_one();
        }
    }

    pub(super) fn updates(&self) -> watch::Receiver<u64> {
        self.revision.subscribe()
    }

    pub(super) fn reconcile_updates(&self) -> watch::Receiver<u64> {
        self.reconcile_rev.subscribe()
    }

    /// Live demand handshake permit: has priority over background prewarm.
    /// `None` when the Channel's share or the node budget stays full until
    /// `deadline`.
    pub(super) async fn dial_permit(
        &self,
        channel: &str,
        deadline: Instant,
    ) -> Option<LiveDialGuard<'_>> {
        self.live_dials.fetch_add(1, Ordering::AcqRel);
        let mut guard = LiveDialGuard {
            pool: self,
            _channel: None,
            _global: None,
        };
        let share = self.channel_handshake_share(channel);
        tokio::time::timeout_at(deadline, async {
            guard._channel = Some(share.acquire_owned().await.expect("live pool"));
            guard._global = Some(self.live_handshakes.acquire().await.expect("live pool"));
        })
        .await
        .ok()?;
        Some(guard)
    }

    fn channel_handshake_share(&self, channel: &str) -> Arc<Semaphore> {
        let mut shares = self.channel_handshakes.lock().unwrap();
        if let Some(share) = shares.get(channel).and_then(Weak::upgrade) {
            return share;
        }
        // A share lives only while a dial holds or awaits it.
        shares.retain(|_, share| share.strong_count() > 0);
        let share = Arc::new(Semaphore::new(CHANNEL_HANDSHAKES));
        shares.insert(channel.to_owned(), Arc::downgrade(&share));
        share
    }

    /// Background prewarm permit: yields whenever live demand is actively dialing.
    pub(super) async fn prewarm_dial_permit(&self) -> tokio::sync::SemaphorePermit<'_> {
        loop {
            if self.live_dials.load(Ordering::Acquire) > 0 {
                let notified = self.live_idle.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if self.live_dials.load(Ordering::Acquire) > 0 {
                    let _ = timeout(Duration::from_millis(250), notified).await;
                    continue;
                }
            }
            return self.prewarm_handshakes.acquire().await.expect("live pool");
        }
    }

    // Limit each group of cold handshakes to the hub's soft active capacity.
    // The gate carries handshake outcome only, never a request or user state.
    // A large frame gets a writer of its own, so it leads and never waits.
    pub(super) fn cold(
        &self,
        route: Digest,
        max_active: usize,
        cold_frame_bytes: usize,
    ) -> Option<Cold> {
        let mut book = self.book.lock().unwrap();
        if book.single_only.contains_key(&route) {
            return None;
        }
        if cold_frame_bytes <= LARGE_COLD_FRAME
            && let Some(flight) = book.dials.get_mut(&route)
            && flight.seats < max_active - mux::headroom(max_active)
            && let Some(tx) = flight.leader.upgrade()
        {
            flight.seats += 1;
            return Some(Cold::Joining(tx.subscribe()));
        }
        if book.dials.len() >= MAX_ROUTES {
            book.dials
                .retain(|_, flight| flight.leader.strong_count() > 0);
            if book.dials.len() >= MAX_ROUTES {
                return None;
            }
        }
        let tx = Arc::new(watch::channel(None).0);
        book.dials.insert(
            route,
            Flight {
                leader: Arc::downgrade(&tx),
                seats: 1,
            },
        );
        Some(Cold::Leader(tx))
    }

    pub(super) fn backing_off(&self, route: Digest) -> bool {
        self.book
            .lock()
            .unwrap()
            .backoff
            .get(&route)
            .is_some_and(|(until, _)| *until > Instant::now())
    }

    pub(super) fn failed(&self, scope: Scope) {
        let mut book = self.book.lock().unwrap();
        if self.generation() == scope.generation {
            book.failed(scope.route);
        }
    }

    pub(super) fn reserve(&self, target: &UpstreamWsTarget) -> Option<OwnedSemaphorePermit> {
        self.book
            .lock()
            .unwrap()
            .permit(&target.channel_id, target.warm_floor())
    }

    pub(super) fn reject_mux(&self, route: Digest) {
        let mut book = self.book.lock().unwrap();
        book.prune();
        if book.single_only.contains_key(&route) {
            return;
        }
        book.idle
            .retain(|idle| idle.ready || idle.scope.route != route);
        if book.single_only.len() < MAX_ROUTES {
            book.single_only
                .insert(route, Instant::now() + Duration::from_secs(300));
        }
        metrics::counter!("monoize_responses_ws_mux_rejected_total").increment(1);
    }

    pub(super) fn refuses_forks(&self, static_route: Digest) -> bool {
        let book = self.book.lock().unwrap();
        book.fork_refusals
            .get(&static_route)
            .is_some_and(|until| *until > Instant::now())
    }

    pub(super) fn reject_forks(&self, static_route: Digest) {
        let mut book = self.book.lock().unwrap();
        book.prune();
        if book.fork_refusals.len() < MAX_ROUTES {
            book.fork_refusals
                .insert(static_route, Instant::now() + FORK_REFUSAL);
        }
        metrics::counter!("monoize_responses_ws_forks_rejected_total").increment(1);
    }

    pub(super) fn attach(
        self: &Arc<Self>,
        scope: Scope,
        mode: AttachMode,
        socket: Socket,
        permit: OwnedSemaphorePermit,
        born: Instant,
        path: &'static str,
    ) -> Checkout {
        let max_age = Duration::from_secs(current().responses_pool_max_age_secs as u64);
        let mut converged: Option<Checkout> = None;
        {
            let mut book = self.book.lock().unwrap();
            if let AttachMode::Mux {
                options,
                cold_frame_bytes,
            } = mode
                && !book.single_only.contains_key(&scope.route)
                && socket.handshake_turn_state().is_none()
            {
                // Converge parallel dials unless the fresh writer avoids blocking
                // existing streams behind a large cold frame.
                if let Some(hub) = book.pick_mux_hub(&scope, cold_frame_bytes, true, false)
                    && let Some(checkout) = self.open_stream(hub, scope, false, "mux_race")
                {
                    converged = Some(checkout);
                }
                if converged.is_none() {
                    // Do not register an already-expired socket as a shared Hub;
                    // serve this turn as a single-use lease instead.
                    if born.elapsed() >= max_age {
                        return Checkout {
                            socket,
                            lease: Lease::single(Arc::downgrade(self), scope, born, permit),
                            parent: None,
                            path,
                        };
                    }
                    let (hub, stream_socket, stream) =
                        Hub::start(socket, permit, scope, born, Arc::downgrade(self), options);
                    book.hubs.push(hub.clone());
                    return Checkout {
                        socket: stream_socket,
                        lease: Lease::mux(Arc::downgrade(self), scope, hub, stream),
                        parent: None,
                        path,
                    };
                }
            } else {
                return Checkout {
                    socket,
                    lease: Lease::single(Arc::downgrade(self), scope, born, permit),
                    parent: None,
                    path,
                };
            }
        }
        // `mux_race` converged onto an existing hub: park the freshly handshaked
        // socket as a ready warm spare instead of wasting the handshake.
        let limits = current();
        let ttl = limits
            .responses_pool_spare_ttl_secs
            .min(limits.responses_pool_max_age_secs);
        let until = born + Duration::from_secs(ttl as u64);
        if until > Instant::now() {
            self.park(
                Scope {
                    identity: None,
                    hint: None,
                    ..scope
                },
                until,
                IdleSocket::Ready(socket, permit, born),
            );
        }
        converged.unwrap()
    }

    fn open_stream(
        self: &Arc<Self>,
        hub: &Arc<Hub>,
        scope: Scope,
        evict: bool,
        path: &'static str,
    ) -> Option<Checkout> {
        let (socket, stream) = hub.open(&scope, evict)?;
        Some(Checkout {
            socket,
            lease: Lease::mux(Arc::downgrade(self), scope, hub.clone(), stream),
            parent: None,
            path,
        })
    }

    fn compatible_hubs(&self, scope: Scope) -> Vec<Arc<Hub>> {
        let age = Duration::from_secs(current().responses_pool_max_age_secs as u64);
        let book = self.book.lock().unwrap();
        if scope.generation != self.generation() || book.single_only.contains_key(&scope.route) {
            return Vec::new();
        }
        book.hubs
            .iter()
            .filter(|hub| hub.can_continue(&scope, age))
            .cloned()
            .collect()
    }

    fn exclusive(self: &Arc<Self>, scope: Scope, history: &History) -> Option<Checkout> {
        scope.identity?;
        let mut candidates: Vec<_> = self
            .compatible_hubs(scope)
            .into_iter()
            .filter_map(|hub| {
                let parent = hub.parent(history, None, &scope, true)?;
                Some((hub, parent))
            })
            .collect();
        candidates.sort_unstable_by_key(|(_, parent)| std::cmp::Reverse(parent.rank(history)));
        for (hub, parent) in candidates {
            if let Some((socket, stream)) = hub.try_claim_exclusive_parent(&scope, &parent) {
                return Some(Checkout {
                    socket,
                    lease: Lease::mux(Arc::downgrade(self), scope, hub, stream),
                    parent: Some(parent),
                    path: "exclusive_tip",
                });
            }
        }
        None
    }

    pub(super) async fn fork(
        self: &Arc<Self>,
        scope: Scope,
        history: &History,
        previous: Option<&str>,
        auto: bool,
        wait: Option<Duration>,
    ) -> Option<Checkout> {
        scope.identity?;
        if previous.is_none() && !auto {
            return None;
        }
        let (hub, parent) = self
            .compatible_hubs(scope)
            .into_iter()
            .filter_map(|hub| {
                let parent = hub.parent(history, previous, &scope, false)?;
                (previous.is_some() || hub.placement(None).permits > 0).then_some((hub, parent))
            })
            .max_by_key(|(_, parent)| parent.rank(history))?;
        let wait = wait.filter(|_| previous.is_some());
        let (socket, stream) = hub
            .acquire_slot(&scope, wait, parent.parent_slot(false))
            .await?;
        Some(Checkout {
            socket,
            lease: Lease::mux(Arc::downgrade(self), scope, hub, stream),
            parent: Some(parent),
            path: "fork",
        })
    }

    fn select_from_book(
        self: &Arc<Self>,
        scope: Scope,
        channel_id: &str,
        warm_floor: usize,
        options: ResponsesOptions,
        query: &ContinuationQuery<'_>,
        mode: CheckoutMode,
    ) -> BookSelection {
        let multiplex = mode == CheckoutMode::SharedMux;
        let dedicated = mode == CheckoutMode::DedicatedPreserve;
        let mut book = self.book.lock().unwrap();
        book.prune();
        let now = Instant::now();
        let mut ready = None;
        let mut static_ready = None;
        let mut matching = None;
        let mut best_rank = None;
        let mut bound = None;
        let allow_mux = multiplex && !book.single_only.contains_key(&scope.route);
        for (i, s) in book.idle.iter().enumerate().rev() {
            let exact_route = s.scope.route == scope.route;
            if !exact_route && (s.ready || s.scope.parent_route != scope.parent_route) {
                if static_ready.is_none()
                    && warm_floor > 0
                    && !scope.has_dynamic_affinity
                    && s.ready
                    && s.scope.route == scope.static_route
                {
                    static_ready = Some(i);
                }
                continue;
            }
            if s.ready {
                ready = Some(i);
                continue;
            }
            // A bound socket carries another lane's continuation state.
            if dedicated
                || scope.identity.is_none()
                || s.scope.identity != scope.identity
                || s.scope.policy != scope.policy
                || query.previous.is_some()
            {
                continue;
            }
            let hinted = scope.matches_hint(s.scope.hint);
            if options.auto_prefix
                && let (Some(h), Some(anchor)) = (query.history, &s.anchor)
                && anchor.policy == scope.policy
                && let Some(mut parent) = ParentMatch::auto(anchor, h)
            {
                parent.matched_hint = hinted;
                let rank = parent.rank(h);
                if best_rank.is_none_or(|best| rank > best) {
                    matching = Some((i, Some(parent)));
                    best_rank = Some(rank);
                }
            } else if !options.auto_prefix
                && s.anchor.is_none()
                && !multiplex
                && (matching.is_none() || hinted)
            {
                matching = Some((i, None));
                if hinted {
                    break;
                }
            }
            // On equal terms the oldest one serves a full request.
            let expendable = s.is_expendable(now);
            let rank = (expendable, hinted);
            if exact_route && !multiplex && bound.is_none_or(|(_, best)| rank >= best) {
                bound = Some((i, rank));
            }
        }
        let may_expand = book.may_expand(channel_id, warm_floor);
        // Without a matching parent, an idle socket of the caller takes a full
        // request. That ends another conversation on it, so one that is likely
        // to go on keeps its socket while the Channel can open another.
        let bound = bound
            .filter(|(_, (expendable, _))| *expendable || !may_expand)
            .map(|(i, _)| i);
        let ready = ready.or(static_ready).or(bound);
        if matching.is_none() && allow_mux {
            let allow_spill = ready.is_none() && !may_expand;
            if let Some(hub) =
                book.pick_mux_hub(&scope, query.cold_frame_bytes, ready.is_some(), allow_spill)
                && let Some(c) = self.open_stream(hub, scope, allow_spill, "mux")
            {
                return BookSelection::Immediate(Box::new(c));
            }
        }
        let Some((index, prefix)) = matching.or_else(|| ready.map(|i| (i, None))) else {
            return BookSelection::None;
        };
        let Some(idle) = book.idle.remove(index) else {
            return BookSelection::None;
        };
        // Hold a `HandoffGuard` across `rx.await` + `attach` so `ensure_floor`
        // counts this transitioning socket until it is registered as a `Hub`,
        // then wakes only AFTER `attach` completes.
        let handoff = if idle.ready {
            let handoff_route = idle.scope.route;
            *book.handoffs.entry(handoff_route).or_default() += 1;
            Some(HandoffGuard {
                pool: Arc::clone(self),
                route: handoff_route,
                generation: scope.generation,
            })
        } else {
            None
        };
        let (tx, rx) = oneshot::channel();
        if idle.acquire.send(tx).is_err() {
            drop(book);
            drop(handoff);
            return BookSelection::None;
        }
        BookSelection::IdleHandoff(rx, prefix.map(Box::new), handoff)
    }

    pub(super) async fn checkout(
        self: &Arc<Self>,
        scope: Scope,
        channel_id: &str,
        warm_floor: usize,
        options: ResponsesOptions,
        query: ContinuationQuery<'_>,
        mode: CheckoutMode,
    ) -> Option<Checkout> {
        let multiplex = mode == CheckoutMode::SharedMux;
        if multiplex
            && options.continuation != Some(false)
            && let Some(h) = query.history
        {
            if options.forks()
                && let Some(c) = self
                    .fork(scope, h, query.previous, options.auto_prefix, query.wait)
                    .await
            {
                return Some(c);
            }
            if query.previous.is_none()
                && !options.forks()
                && options.auto_prefix
                && let Some(c) = self.exclusive(scope, h)
            {
                return Some(c);
            }
        }
        let (rx, prefix, _handoff) =
            match self.select_from_book(scope, channel_id, warm_floor, options, &query, mode) {
                BookSelection::Immediate(checkout) => return Some(*checkout),
                BookSelection::IdleHandoff(rx, prefix, handoff) => (rx, prefix, handoff),
                BookSelection::None => return None,
            };
        // Handoff is local. Never wait on a busy lane or a connection attempt.
        let out = match rx.await.ok()? {
            IdleSocket::Ready(socket, permit, born) => {
                let attach = if multiplex {
                    AttachMode::Mux {
                        options,
                        cold_frame_bytes: query.cold_frame_bytes,
                    }
                } else {
                    AttachMode::Single
                };
                let path = if mode == CheckoutMode::DedicatedPreserve {
                    "preserve_ready"
                } else {
                    "ready"
                };
                Some(self.attach(scope, attach, socket, permit, born, path))
            }
            IdleSocket::Bound(socket, mut lease) => {
                let parent = prefix.map(|parent| *parent);
                // A transport token belongs only to a verified continuation,
                // and a full request rebinds the socket to the caller's scope.
                if parent.is_none() {
                    lease.turn_state = None;
                }
                lease.scope.hint = scope.hint;
                Some(Checkout {
                    socket,
                    lease: *lease,
                    parent,
                    path: "bound",
                })
            }
        };
        drop(_handoff);
        out
    }
}
