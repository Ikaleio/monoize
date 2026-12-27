use super::super::*;
use super::route::{Idle, IdleSocket, MAX_ROUTES, Recipe, Scope, Warm};
use crate::runtime_settings::current;
use history::Digest;
use std::sync::atomic::AtomicUsize;
use tokio::sync::{OwnedSemaphorePermit, oneshot};
use tokio::time::Instant;

struct DesiredRoutes {
    desired: HashMap<Digest, (usize, UpstreamWsTarget)>,
    exact_routes: HashSet<Digest>,
    static_routes: HashSet<Digest>,
    channel_floors: HashMap<String, usize>,
}

fn collect_desired_routes(pool: &WsPool, active_targets: Vec<UpstreamWsTarget>) -> DesiredRoutes {
    let mut desired: HashMap<Digest, (usize, UpstreamWsTarget)> = HashMap::new();
    let mut exact_routes = HashSet::with_capacity(active_targets.len());
    let mut static_routes = HashSet::with_capacity(active_targets.len());
    let mut channel_floors: HashMap<String, usize> = HashMap::new();

    for target in active_targets {
        if !std::ptr::eq(pool, target.pool.as_ref()) {
            continue;
        }
        let route = target.route();
        let static_route = target.static_route();
        let floor = target.warm_floor();
        exact_routes.insert(route);
        static_routes.insert(static_route);
        match desired.get_mut(&route) {
            Some((existing_floor, existing_target)) => {
                if floor > *existing_floor {
                    *existing_floor = floor;
                    existing_target.options.min_warm_connections =
                        target.options.min_warm_connections;
                }
            }
            None => {
                desired.insert(route, (floor, target));
            }
        }
    }
    for (floor, target) in desired.values() {
        if *floor > 0 {
            *channel_floors.entry(target.channel_id.clone()).or_default() += *floor;
        }
    }
    DesiredRoutes {
        desired,
        exact_routes,
        static_routes,
        channel_floors,
    }
}

impl WsPool {
    /// Targeted per-channel reconciliation: retires ONLY hubs, idle sockets,
    /// and warm workers whose physical channel route disappeared or changed,
    /// updates warm floors in place on unchanged routes, and leaves all
    /// unrelated healthy channels and continuations untouched.
    pub fn reconcile_channels(&self, active_targets: Vec<UpstreamWsTarget>) {
        let DesiredRoutes {
            desired,
            exact_routes,
            static_routes,
            channel_floors,
        } = collect_desired_routes(self, active_targets);

        let mut to_spawn: Vec<(UpstreamWsTarget, Scope, usize)> = Vec::new();
        let generation = self.generation();
        {
            let mut book = self.book.lock().unwrap();
            let is_active = |route: Digest, static_route: Digest, _has_dynamic_affinity: bool| {
                exact_routes.contains(&route) || static_routes.contains(&static_route)
            };

            book.hubs.retain(|hub| {
                if !hub.send_closed()
                    && is_active(hub.route, hub.static_route, hub.has_dynamic_affinity)
                {
                    true
                } else {
                    hub.close();
                    false
                }
            });
            book.idle.retain(|idle| {
                is_active(
                    idle.scope.route,
                    idle.scope.static_route,
                    idle.scope.has_dynamic_affinity,
                )
            });
            book.backoff.retain(|route, _| exact_routes.contains(route));
            book.single_only
                .retain(|route, _| exact_routes.contains(route));
            book.fork_refusals
                .retain(|route, _| static_routes.contains(route));
            book.dials.retain(|route, _| exact_routes.contains(route));
            book.active_routes = Some((exact_routes, static_routes));

            book.warm.retain(|route, warm| match desired.get(route) {
                Some((floor, _)) if *floor > 0 => {
                    warm.floor.store(*floor, Ordering::Release);
                    warm.wake.notify_one();
                    true
                }
                _ => {
                    warm.stop.send_replace(true);
                    false
                }
            });

            // Expand existing channel permit semaphores if a warm floor grew.
            let configured = current().responses_pool_channel_connections;
            for (channel_id, floor) in &channel_floors {
                let target_limit = configured.max(*floor);
                if let Some((weak, prev_limit)) = book.channels.get_mut(channel_id)
                    && let Some(slots) = weak.upgrade()
                    && target_limit > *prev_limit
                {
                    slots.add_permits(target_limit - *prev_limit);
                    *prev_limit = target_limit;
                }
            }

            for (route, (floor, target)) in desired {
                if floor > 0 && !book.warm.contains_key(&route) {
                    let scope = Scope {
                        route,
                        parent_route: route,
                        static_route: target.static_route(),
                        has_dynamic_affinity: target.has_dynamic_affinity(),
                        generation,
                        identity: None,
                        hint: None,
                        policy: Default::default(),
                    };
                    to_spawn.push((target, scope, floor));
                }
            }
            self.reconcile_rev
                .send_modify(|version| *version = version.wrapping_add(1));
        }

        for (target, scope, _floor) in to_spawn {
            target.pool.ensure_floor(&target, scope);
        }
    }

    fn ensure_floor(self: &Arc<Self>, target: &UpstreamWsTarget, scope: Scope) {
        let floor = target.warm_floor();
        if floor == 0 {
            return;
        }
        let mut book = self.book.lock().unwrap();
        if scope.generation != self.generation() {
            return;
        }
        if let Some(existing) = book.warm.get(&scope.route) {
            if floor > existing.floor.load(Ordering::Relaxed) {
                existing.floor.store(floor, Ordering::Release);
                existing.wake.notify_one();
            }
            return;
        }
        if book.warm.len() >= MAX_ROUTES {
            return;
        }
        let floor_atomic = Arc::new(AtomicUsize::new(floor));
        let wake = Arc::new(tokio::sync::Notify::new());
        let (stop_tx, mut stop_rx) = watch::channel(false);
        book.warm.insert(
            scope.route,
            Warm {
                floor: floor_atomic.clone(),
                channel_id: target.channel_id.clone(),
                wake: wake.clone(),
                stop: stop_tx,
            },
        );
        let mut revision = self.revision.subscribe();
        drop(book);
        let recipe = Arc::new(Recipe::new(target));
        let pool = Arc::downgrade(self);
        let scope = Scope {
            identity: None,
            hint: None,
            ..scope
        };
        tokio::spawn(async move {
            loop {
                if *stop_rx.borrow() {
                    return;
                }
                let goal = floor_atomic.load(Ordering::Acquire);
                if goal == 0 {
                    return;
                }
                let retry = {
                    let Some(pool) = pool.upgrade() else {
                        return;
                    };
                    pool.fill(scope, goal, true, || recipe.clone())
                };
                tokio::select! {
                    biased;
                    _ = revision.changed() => return,
                    _ = stop_rx.changed() => {
                        if *stop_rx.borrow() { return; }
                    }
                    _ = wake.notified() => {},
                    _ = async { if let Some(t) = retry { tokio::time::sleep_until(t).await } }, if retry.is_some() => {},
                }
            }
        });
    }

    /// Decides whether an idle mux hub should stay warm to satisfy the route's
    /// configured `min_warm_connections` floor, or retire back toward the floor.
    pub(in crate::upstream_websocket) fn should_keep_idle_hub(
        &self,
        route: Digest,
        born: Instant,
    ) -> bool {
        let settings = current();
        let max_age = Duration::from_secs(settings.responses_pool_max_age_secs as u64);
        if born.elapsed() >= max_age {
            return false;
        }
        let book = self.book.lock().unwrap();
        let Some(warm) = book.warm.get(&route) else {
            return false;
        };
        let floor = warm.floor.load(Ordering::Relaxed);
        if floor == 0 {
            return false;
        }
        let ready = book
            .idle
            .iter()
            .filter(|s| s.ready && s.scope.route == route && !s.acquire.is_closed())
            .count();
        ready + book.live_hub_count(route, max_age) + book.handoff_count(route) <= floor
    }

    fn refresh_spare(&self, route: Digest, deadline: Instant, born: Instant) -> Option<Instant> {
        let mut book = self.book.lock().unwrap();
        let max_age = Duration::from_secs(current().responses_pool_max_age_secs as u64);
        let floor = book.warm.get(&route)?.floor.load(Ordering::Relaxed);
        if floor == 0 {
            return None;
        }
        let next = born + max_age;
        if next <= Instant::now() {
            return None;
        }
        let kept_ready = book
            .idle
            .iter()
            .filter(|s| s.ready && s.scope.route == route && s.until > deadline)
            .count();
        if book.live_hub_count(route, max_age) + kept_ready + book.handoff_count(route) >= floor {
            return None;
        }
        let slot = book
            .idle
            .iter_mut()
            .find(|s| s.ready && s.scope.route == route && s.until == deadline)?;
        slot.until = next;
        Some(next)
    }

    pub(super) fn park(self: &Arc<Self>, scope: Scope, until: Instant, mut socket: IdleSocket) {
        let (tx, rx) = oneshot::channel::<oneshot::Sender<IdleSocket>>();
        let (ready, anchor) = match &socket {
            IdleSocket::Ready(..) => (true, None),
            IdleSocket::Bound(_, lease) => (false, lease.anchor.clone()),
        };
        {
            let mut book = self.book.lock().unwrap();
            if scope.generation != self.generation()
                || !book.is_route_active(
                    scope.route,
                    scope.static_route,
                    scope.has_dynamic_affinity,
                )
            {
                return;
            }
            book.prune();
            let limit = current()
                .responses_pool_max_idle
                .max(book.total_warm_floor());
            if book.idle.len() >= limit {
                // New idle continuations cannot evict reserved hot spares.
                if let Some(i) = book
                    .idle
                    .iter()
                    .position(|s| !s.ready || !book.warm.contains_key(&s.scope.route))
                {
                    book.idle.remove(i);
                } else {
                    return;
                }
            }
            book.idle.push_back(Idle {
                scope,
                parked: Instant::now(),
                until,
                ready,
                anchor,
                acquire: tx,
            });
        }
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            let born = match &socket {
                IdleSocket::Ready(_, _, born) => *born,
                IdleSocket::Bound(_, lease) => lease.born,
            };
            let io = match &mut socket {
                IdleSocket::Ready(io, ..) | IdleSocket::Bound(io, ..) => io,
            };
            // Reading also handles ping/close. Unexpected data after a terminal
            // must never enter the next client's decoder.
            let mut deadline = until;
            let mut rx = rx;
            let handoff = loop {
                tokio::select! {
                    biased;
                    _ = tokio::time::sleep_until(deadline) => {
                        if !ready { break None; }
                        let Some(pool) = weak.upgrade() else { break None };
                        let Some(next) = pool.refresh_spare(scope.route, deadline, born) else { break None };
                        deadline = next;
                    }
                    res = io.next_text() => {
                        // A normal upstream idle Close (`Ok(None)`) after the
                        // socket has lived past initial setup is not a failure.
                        let unexpected =
                            res.is_err() || born.elapsed() < Duration::from_secs(5);
                        if ready && unexpected && let Some(pool) = weak.upgrade() {
                            pool.failed(scope);
                        }
                        break None;
                    }
                    demand = &mut rx => break demand.ok(),
                }
            };
            drop(rx);
            if let Some(reply) = handoff {
                let _ = reply.send(socket);
            } else {
                let _ = timeout(Duration::from_secs(1), io.close()).await;
                if ready && let Some(pool) = weak.upgrade() {
                    pool.wake(scope.route);
                }
            }
        });
    }

    /// Burst spares expand an enabled warm pool. A zero floor is demand-only,
    /// including detached checkouts before the request's own cold dial.
    /// Only reconciliation creates floor workers. A request route carries its
    /// forwarded client headers, so a worker per route would pin sockets and
    /// raise the Channel cap for every distinct header set. Bursts top up the
    /// Channel's static route, whose spares this request can adopt.
    pub(in crate::upstream_websocket) fn replenish(
        self: &Arc<Self>,
        target: &UpstreamWsTarget,
        scope: Scope,
    ) {
        if target.warm_floor() == 0 || scope.has_dynamic_affinity {
            return;
        }
        let limits = current();
        let extra = limits.responses_pool_spares_per_route;
        if extra == 0 {
            return;
        }
        let near_capacity = {
            let book = self.book.lock().unwrap();
            let age = Duration::from_secs(limits.responses_pool_max_age_secs as u64);
            !book
                .hubs
                .iter()
                .any(|h| h.can_accept(scope.route, age) && h.has_fresh_room())
        };
        if near_capacity {
            // Burst spares beyond active hubs so bursts auto-scale smoothly
            // beyond `min_warm_connections` without waiting on handshakes.
            let spare = Scope {
                route: scope.static_route,
                identity: None,
                hint: None,
                ..scope
            };
            self.fill(spare, extra, false, || Arc::new(Recipe::new(target)));
        }
    }

    fn spawn_prewarm_dial(
        self: &Arc<Self>,
        scope: Scope,
        recipe: Arc<Recipe>,
        permit: OwnedSemaphorePermit,
        mut stop: watch::Receiver<bool>,
    ) {
        let route = scope.route;
        let pool = Arc::downgrade(self);
        let mut revision = self.revision.subscribe();
        let scope = Scope {
            identity: None,
            hint: None,
            ..scope
        };
        tokio::spawn(async move {
            let Some(pool) = pool.upgrade() else { return };
            let result = tokio::select! {
                biased;
                _ = revision.changed() => return,
                // Unlike invalidation, dropping a route's floor leaves the
                // book intact. Release its filling count without backoff.
                _ = stop.changed() => None,
                result = async {
                    let _permit = pool.prewarm_dial_permit().await;
                    let born = Instant::now();
                    let result = connect_responses_websocket(
                        &recipe.base_url,
                        &recipe.headers,
                        recipe.proxy.as_deref(),
                        recipe.timeout_ms,
                    )
                    .await;
                    metrics::histogram!("monoize_responses_ws_handshake_seconds").record(born.elapsed().as_secs_f64());
                    metrics::counter!("monoize_responses_ws_handshake_total", "result" => if result.is_ok() { "ok" } else { "error" }).increment(1);
                    result.map(|socket| (socket, born))
                } => Some(result),
            };
            // Publish before decrementing filling, so other requests never
            // see an artificial gap and overfill the target.
            let failed = matches!(result, Some(Err(_)));
            let succeeded = matches!(result, Some(Ok(_)));
            if let Some(Ok((socket, born))) = result {
                let limits = current();
                let ttl = limits
                    .responses_pool_spare_ttl_secs
                    .min(limits.responses_pool_max_age_secs);
                // Stagger retirement even when a burst upgraded a whole
                // batch in the same scheduler tick. Never extend max age.
                static RETIRE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
                let phase = RETIRE.fetch_add(1, Ordering::Relaxed) % 128;
                let spread = Duration::from_secs(ttl as u64).min(Duration::from_secs(10));
                let until = born + Duration::from_secs(ttl as u64) - spread * (phase as u32) / 256;
                pool.park(scope, until, IdleSocket::Ready(socket, permit, born));
            }
            let mut book = pool.book.lock().unwrap();
            if scope.generation != pool.generation() {
                return;
            }
            if let Some(n) = book.filling.get_mut(&route) {
                *n -= 1;
                if *n == 0 {
                    book.filling.remove(&route);
                }
            }
            if succeeded {
                book.succeeded(route);
            } else if failed {
                metrics::counter!("monoize_responses_ws_preconnect_failures_total").increment(1);
                book.failed(route);
            }
            if let Some(warm) = book.warm.get(&route) {
                warm.wake.notify_one();
            }
        });
    }

    fn fill(
        self: &Arc<Self>,
        scope: Scope,
        goal: usize,
        count_hubs: bool,
        recipe: impl FnOnce() -> Arc<Recipe>,
    ) -> Option<Instant> {
        let route = scope.route;
        let limits = current();
        let max_age = Duration::from_secs(limits.responses_pool_max_age_secs as u64);
        let mut book = self.book.lock().unwrap();
        if self.generation() != scope.generation
            || !book.is_route_active(scope.route, scope.static_route, scope.has_dynamic_affinity)
        {
            return None;
        }
        book.prune();
        if let Some(&(until, _)) = book.backoff.get(&route)
            && until > Instant::now()
        {
            return Some(until);
        }
        let ready = book
            .idle
            .iter()
            .filter(|s| s.ready && s.scope.route == route)
            .count();
        let (live_hubs, handoffs) = if count_hubs {
            (
                book.live_hub_count(route, max_age),
                book.handoff_count(route),
            )
        } else {
            (0, 0)
        };
        let pending = book.filling.get(&route).copied().unwrap_or_default();
        let need = goal.saturating_sub(ready + live_hubs + handoffs + pending);
        if need == 0 {
            return None;
        }
        // Reconciliation can retire a worker between its wakeup and this lock.
        let stop = book.warm.get(&route)?.stop.subscribe();
        let recipe = recipe();
        if !count_hubs && !book.may_expand(&recipe.channel_id, 0) {
            return None;
        }
        let cap = limits
            .responses_pool_max_idle
            .max(book.total_warm_floor())
            .max(goal);
        let filling = book.filling.values().sum::<usize>();
        // A parked lineage is expendable when it crowds out a configured
        // warm floor. Its next request can use the full assembled history.
        while book.idle.len() + filling >= cap {
            let Some(i) = book.idle.iter().position(|s| !s.ready) else {
                break;
            };
            book.idle.remove(i);
        }
        let room = cap.saturating_sub(book.idle.len() + filling);
        let batch = need.min(room).min(32usize.saturating_sub(pending));
        if batch == 0 {
            return (pending == 0).then(|| Instant::now() + Duration::from_secs(5));
        }
        let floor_for_permit = if count_hubs { goal } else { 0 };
        let mut started = 0;
        for _ in 0..batch {
            let Some(permit) = book.permit(&recipe.channel_id, floor_for_permit) else {
                break;
            };
            *book.filling.entry(route).or_default() += 1;
            started += 1;
            self.spawn_prewarm_dial(scope, recipe.clone(), permit, stop.clone());
        }
        if started == 0 && pending == 0 {
            Some(Instant::now() + Duration::from_secs(5))
        } else {
            None
        }
    }
}
