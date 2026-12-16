use super::*;
use history::{Digest, Tip};
use mux::Hub;
use std::sync::{Mutex, Weak};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};
use tokio::time::Instant;

use crate::runtime_settings::current;

const MAX_ROUTES: usize = 1024;
const MAX_ANCHOR_ID: usize = 512;

pub(super) type Socket = Box<dyn ResponsesWsSession>;

#[derive(Clone, Copy)]
pub(super) struct Scope {
    pub route: Digest,
    pub identity: Option<Digest>,
}

pub(super) struct Anchor {
    _memory: super::ByteCharge,
    pub id: String,
    pub public: String,
    pub tip: Tip,
}

impl Anchor {
    pub fn new(id: &str, public: &str, tip: Tip) -> Option<Arc<Self>> {
        if id.is_empty() || id.len() > MAX_ANCHOR_ID {
            return None;
        }
        let memory = history::reserve(size_of::<Self>() + id.len() + public.len())?;
        Some(Arc::new(Self {
            id: id.to_owned(),
            public: public.to_owned(),
            tip,
            _memory: memory,
        }))
    }
}

/// A physical socket is either owned by one stream, or by the mux driver.
/// Neither socket count nor the number of waiting requests can grow on a miss.
pub(super) struct Lease {
    pool: Weak<WsPool>,
    pub scope: Scope,
    pub anchor: Option<Arc<Anchor>>,
    pub turn_state: Option<String>,
    pub reusable: bool,
    pub stream: Option<mux::Registration>,
    pub born: Instant,
    _physical: Option<OwnedSemaphorePermit>,
}

impl Lease {
    pub fn publish(&mut self, anchor: Option<Arc<Anchor>>) {
        if let Some(stream) = &self.stream {
            stream.publish(anchor.clone());
        }
        self.anchor = anchor;
    }

    pub fn park(self, socket: Socket) {
        let Some(pool) = self.pool.upgrade() else {
            return;
        };
        if self.anchor.is_none() && self.scope.identity.is_none() && self.stream.is_none() {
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
        pool.park(scope, until, IdleSocket::Bound(socket, self));
    }
}

pub(super) enum IdleSocket {
    Ready(Socket, OwnedSemaphorePermit, Instant),
    Bound(Socket, Lease),
}

struct Idle {
    scope: Scope,
    until: Instant,
    ready: bool,
    tip: Option<Tip>,
    acquire: oneshot::Sender<oneshot::Sender<IdleSocket>>,
}

#[derive(Default)]
struct Book {
    idle: VecDeque<Idle>,
    channels: HashMap<String, Weak<Semaphore>>,
    filling: HashMap<Digest, usize>,
    hubs: Vec<Weak<Hub>>,
    backoff: HashMap<Digest, Instant>,
    single_only: HashMap<Digest, Instant>,
}

impl Book {
    fn permit(&mut self, channel: &str) -> Option<OwnedSemaphorePermit> {
        let slots = match self.channels.get(channel).and_then(Weak::upgrade) {
            Some(slots) => slots,
            None => {
                if self.channels.len() >= MAX_ROUTES {
                    self.channels.retain(|_, w| w.strong_count() != 0);
                    if self.channels.len() >= MAX_ROUTES {
                        return None;
                    }
                }
                let slots = Arc::new(Semaphore::new(current().responses_pool_channel_connections));
                self.channels
                    .insert(channel.to_owned(), Arc::downgrade(&slots));
                slots
            }
        };
        slots.try_acquire_owned().ok()
    }

    fn prune(&mut self) {
        let now = Instant::now();
        self.idle
            .retain(|s| s.until > now && !s.acquire.is_closed());
        self.hubs.retain(|hub| hub.strong_count() > 0);
        self.backoff.retain(|_, until| *until > now);
        self.single_only.retain(|_, until| *until > now);
    }
}

#[derive(Default)]
pub(crate) struct WsPool {
    book: Mutex<Book>,
}

pub(super) struct Checkout {
    pub socket: Socket,
    pub lease: Lease,
    pub parent: Option<(Arc<Anchor>, usize)>,
    pub path: &'static str,
}

impl WsPool {
    pub(super) fn reserve(&self, target: &UpstreamWsTarget) -> Option<OwnedSemaphorePermit> {
        self.book.lock().unwrap().permit(&target.channel_id)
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

    fn park(&self, scope: Scope, until: Instant, mut socket: IdleSocket) {
        let (tx, rx) = oneshot::channel::<oneshot::Sender<IdleSocket>>();
        let (ready, tip) = match &socket {
            IdleSocket::Ready(..) => (true, None),
            IdleSocket::Bound(_, lease) => (false, lease.anchor.as_ref().map(|a| a.tip.clone())),
        };
        {
            let mut book = self.book.lock().unwrap();
            book.prune();
            while book.idle.len() >= current().responses_pool_max_idle {
                if ready {
                    return;
                }
                let i = book.idle.iter().position(|s| s.ready).unwrap_or(0);
                book.idle.remove(i);
            }
            book.idle.push_back(Idle {
                scope,
                until,
                ready,
                tip,
                acquire: tx,
            });
        }
        tokio::spawn(async move {
            let io = match &mut socket {
                IdleSocket::Ready(io, ..) | IdleSocket::Bound(io, ..) => io,
            };
            // Reading also handles ping/close. Unexpected data after a terminal
            // must never enter the next client's decoder.
            let handoff = tokio::select! {
                biased;
                _ = tokio::time::sleep_until(until) => None,
                _ = io.next_text() => None,
                demand = rx => demand.ok(),
            };
            if let Some(reply) = handoff {
                let _ = reply.send(socket);
            } else {
                let _ = timeout(Duration::from_secs(1), io.close()).await;
            }
        });
    }

    /// Only handshake. No synthetic generation, billing, channel selection or
    /// downstream latency is needed to replenish a spare.
    pub(super) fn replenish(self: &Arc<Self>, target: &UpstreamWsTarget, scope: Scope) {
        let route = scope.route;
        let limits = current();
        let mut book = self.book.lock().unwrap();
        book.prune();
        if book.backoff.contains_key(&route) || book.filling.len() >= limits.responses_pool_max_idle
        {
            return;
        }
        let idle = book
            .idle
            .iter()
            .filter(|s| s.ready && s.scope.route == route)
            .count();
        let pending = book.filling.get(&route).copied().unwrap_or_default();
        if pending + idle >= limits.responses_pool_spares_per_route
            || book.idle.len() + book.filling.values().sum::<usize>()
                >= limits.responses_pool_max_idle
        {
            return;
        }
        let Some(permit) = book.permit(&target.channel_id) else {
            return;
        };
        *book.filling.entry(route).or_default() += 1;
        drop(book);
        let pool = Arc::downgrade(self);
        let target = target.clone();
        tokio::spawn(async move {
            let born = Instant::now();
            let result = connect_with_turn_state(&target, None).await;
            let Some(pool) = pool.upgrade() else { return };
            {
                let mut book = pool.book.lock().unwrap();
                if let Some(n) = book.filling.get_mut(&route) {
                    *n -= 1;
                    if *n == 0 {
                        book.filling.remove(&route);
                    }
                }
                if result.is_err() && book.backoff.len() < MAX_ROUTES {
                    book.backoff
                        .insert(route, Instant::now() + Duration::from_secs(60));
                }
            }
            match result {
                Ok(socket) => pool.park(
                    scope,
                    Instant::now()
                        + Duration::from_secs(
                            limits
                                .responses_pool_spare_ttl_secs
                                .min(limits.responses_pool_max_age_secs)
                                as u64,
                        ),
                    IdleSocket::Ready(socket, permit, born),
                ),
                Err(_) => {
                    metrics::counter!("monoize_responses_ws_preconnect_failures_total").increment(1)
                }
            }
        });
    }

    pub(super) fn attach(
        self: &Arc<Self>,
        scope: Scope,
        multiplex: bool,
        socket: Socket,
        permit: OwnedSemaphorePermit,
        born: Instant,
        path: &'static str,
    ) -> Checkout {
        let mut book = self.book.lock().unwrap();
        if multiplex
            && !book.single_only.contains_key(&scope.route)
            && socket.handshake_turn_state().is_none()
        {
            let (hub, socket, stream) =
                Hub::start(socket, permit, scope, born, Arc::downgrade(self));
            book.hubs.push(Arc::downgrade(&hub));
            return Checkout {
                socket,
                lease: Lease {
                    pool: Arc::downgrade(self),
                    scope,
                    born,
                    stream: Some(stream),
                    anchor: None,
                    turn_state: None,
                    reusable: false,
                    _physical: None,
                },
                parent: None,
                path,
            };
        }
        Checkout {
            socket,
            lease: Lease {
                pool: Arc::downgrade(self),
                scope,
                born,
                stream: None,
                anchor: None,
                turn_state: None,
                reusable: false,
                _physical: Some(permit),
            },
            parent: None,
            path,
        }
    }

    fn open_stream(
        self: &Arc<Self>,
        hub: &Arc<Hub>,
        scope: Scope,
        parent: Option<(Arc<Anchor>, usize)>,
        path: &'static str,
    ) -> Option<Checkout> {
        let (socket, stream) = hub.open(scope.identity)?;
        Some(Checkout {
            socket,
            lease: Lease {
                pool: Arc::downgrade(self),
                scope,
                born: hub.born,
                stream: Some(stream),
                anchor: None,
                turn_state: None,
                reusable: false,
                _physical: None,
            },
            parent,
            path,
        })
    }

    pub(super) async fn checkout(
        self: &Arc<Self>,
        scope: Scope,
        options: ResponsesOptions,
        history: Option<&History>,
        previous: Option<&str>,
    ) -> Option<Checkout> {
        let multiplex = options.multiplex == Some(true);
        let (rx, prefix) = {
            let mut book = self.book.lock().unwrap();
            book.prune();
            let mut ready = None;
            let mut matching = None;
            let allow_mux = multiplex && !book.single_only.contains_key(&scope.route);
            for (i, s) in book.idle.iter().enumerate().rev() {
                if s.scope.route != scope.route {
                    continue;
                }
                if s.ready {
                    ready = Some(i);
                    continue;
                }
                if s.scope.identity != scope.identity || previous.is_some() {
                    continue;
                }
                let prefix = if options.auto_prefix {
                    history.zip(s.tip.as_ref()).and_then(|(h, tip)| h.tail(tip))
                } else {
                    None
                };
                if prefix.is_some()
                    || (scope.identity.is_some() && !options.auto_prefix && s.tip.is_none())
                {
                    matching = Some((i, prefix));
                    break;
                }
            }
            if matching.is_none() && allow_mux {
                let hubs = || {
                    book.hubs.iter().filter_map(Weak::upgrade).filter(|h| {
                        h.route == scope.route
                            && h.born.elapsed()
                                < Duration::from_secs(current().responses_pool_max_age_secs as u64)
                    })
                };
                if options.fork == Some(true)
                    && let Some(h) = history
                {
                    for hub in hubs() {
                        if let Some(parent) =
                            hub.parent(h, previous, scope.identity, options.auto_prefix)
                            && let Some(c) = self.open_stream(&hub, scope, Some(parent), "fork")
                        {
                            return Some(c);
                        }
                    }
                }
                for hub in hubs() {
                    if let Some(c) = self.open_stream(&hub, scope, None, "mux") {
                        return Some(c);
                    }
                }
            }
            let (index, prefix) = matching.or_else(|| ready.map(|i| (i, None)))?;
            let idle = book.idle.remove(index)?;
            let (tx, rx) = oneshot::channel();
            idle.acquire.send(tx).ok()?;
            (rx, prefix)
        };
        // Handoff is local. Never wait on a busy lane or a connection attempt.
        match rx.await.ok()? {
            IdleSocket::Ready(socket, permit, born) => {
                Some(self.attach(scope, multiplex, socket, permit, born, "ready"))
            }
            IdleSocket::Bound(socket, lease) => {
                let parent = lease.anchor.clone().zip(prefix);
                Some(Checkout {
                    socket,
                    lease,
                    parent,
                    path: "bound",
                })
            }
        }
    }
}
