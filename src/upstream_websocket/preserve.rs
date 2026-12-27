//! Dedicated upstream sockets that carry a downstream connection's named
//! `stream_id` lanes verbatim. One socket per route serves only one downstream
//! connection and is closed, never parked, when that connection ends.

use super::connect::DialError;
use super::*;
use crate::monoize_routing::ResponsesNamedStreams;
use history::Digest;
use pool::{ParentMatch, Socket};
use std::sync::Weak;
use std::sync::atomic::AtomicU64;
use tokio::time::Instant;

/// Frames a lane may hold before the driver detaches it as a slow consumer.
const LANE_FRAMES: usize = 4096;
/// Completed responses any lane of one socket may continue (WS forks).
const MAX_ANCHORS: usize = 64;
/// Unscoped upstream errors waiting for the downstream connection.
const MAX_NOTICES: usize = 16;

/// The parent of a dedicated-socket turn, published by any lane of the same
/// socket. The upstream keeps it on this socket, so the create continues it
/// with the client's `previous_response_id` verbatim.
pub(super) fn parent(
    slot: &ResponsesWsSlot,
    turn: &ResponsesWsTurn,
    history: Option<&History>,
    policy: Digest,
) -> Option<ParentMatch> {
    let binding = slot.preserve.as_ref()?;
    let previous = turn.previous_response_id.as_deref()?;
    if slot.pending_steer_parts != 0 {
        return None;
    }
    let anchor = binding
        .driver
        .anchors
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|anchor| anchor.public == previous && anchor.policy == policy)
        .cloned()?;
    let matched = history?.explicit(&anchor.tip)?;
    Some(ParentMatch::explicit(&anchor, matched))
}

/// The connection's dedicated sockets serve this attempt when the API key
/// forces named streams, or when a named lane reaches a preserving Channel.
pub(super) fn activation(
    turn: &ResponsesWsTurn,
    target: &UpstreamWsTarget,
) -> Option<Arc<PreserveConnection>> {
    let connection = turn.preserve_connection.as_ref()?;
    (turn.force_named
        || (turn.downstream_stream_id.is_some()
            && target.options.named_streams == ResponsesNamedStreams::Preserve))
        .then(|| connection.clone())
}

/// Where an upstream close between turns ends the downstream connection: on
/// dedicated named-stream sockets and on the default lane's own socket.
pub(super) fn close_sink(
    turn: &ResponsesWsTurn,
    preserve: bool,
) -> Option<Weak<PreserveConnection>> {
    let connection = turn.preserve_connection.as_ref()?;
    (preserve || turn.downstream_stream_id.is_none()).then(|| Arc::downgrade(connection))
}

/// RFC 6455 status of an upstream socket's end, relayed to the downstream connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpstreamCloseFrame {
    pub(crate) code: u16,
    pub(crate) reason: String,
}

impl UpstreamCloseFrame {
    /// The transport ended without a close frame. Never valid on the wire.
    pub(crate) const ABNORMAL: u16 = 1006;
    /// The close frame carried no status. Never valid on the wire.
    pub(crate) const NO_STATUS: u16 = 1005;

    pub(super) fn abnormal() -> Self {
        Self {
            code: Self::ABNORMAL,
            reason: String::new(),
        }
    }

    pub(super) fn no_status() -> Self {
        Self {
            code: Self::NO_STATUS,
            reason: String::new(),
        }
    }
}

/// The dedicated upstream sockets of one downstream WebSocket connection.
pub(crate) struct PreserveConnection {
    drivers: std::sync::Mutex<Drivers>,
    /// Serializes dials so concurrent lanes share one socket per route.
    dial: AsyncMutex<()>,
    close: watch::Sender<Option<UpstreamCloseFrame>>,
    notices: mpsc::Sender<Value>,
    notices_rx: std::sync::Mutex<Option<mpsc::Receiver<Value>>>,
}

#[derive(Default)]
struct Drivers {
    live: Vec<Arc<Driver>>,
    closed: bool,
}

impl PreserveConnection {
    pub(crate) fn new() -> Arc<Self> {
        let (notices, notices_rx) = mpsc::channel(MAX_NOTICES);
        Arc::new(Self {
            drivers: std::sync::Mutex::default(),
            dial: AsyncMutex::new(()),
            close: watch::channel(None).0,
            notices,
            notices_rx: std::sync::Mutex::new(Some(notices_rx)),
        })
    }

    /// Unscoped upstream errors of the dedicated sockets, such as a
    /// connection-level limit. The downstream connection relays them unscoped.
    pub(crate) fn take_notices(&self) -> Option<mpsc::Receiver<Value>> {
        self.notices_rx.lock().unwrap().take()
    }

    /// Refuses new lanes, and closes every dedicated upstream socket once its last lane is gone. A
    /// lane stays for as long as its turn still has to learn what it cost.
    pub(crate) fn close(&self) {
        let drivers = {
            let mut drivers = self.drivers.lock().unwrap();
            drivers.closed = true;
            std::mem::take(&mut drivers.live)
        };
        for driver in drivers {
            let lanes = driver.lanes.lock().unwrap();
            driver.retired.store(true, Ordering::Release);
            if lanes.is_empty() {
                driver.stop.notify_one();
            }
        }
    }

    /// The upstream close that ends this downstream connection. Read the
    /// current value before awaiting `changed()`.
    pub(crate) fn subscribe_close(&self) -> watch::Receiver<Option<UpstreamCloseFrame>> {
        self.close.subscribe()
    }

    pub(super) fn publish_close(&self, frame: UpstreamCloseFrame) {
        if !self.drivers.lock().unwrap().closed {
            self.close.send_replace(Some(frame));
        }
    }

    /// Registers lane `key` on the route's dedicated socket, opening the
    /// socket from the route's warm spares or a fresh dial when needed.
    pub(super) async fn open_lane(
        self: &Arc<Self>,
        target: &UpstreamWsTarget,
        scope: pool::Scope,
        pooled: bool,
        key: Option<String>,
    ) -> Result<(Socket, Binding), DialError> {
        let driver = match self.live_driver(scope.route)? {
            Some(driver) => driver,
            None => {
                let _dial = self.dial.lock().await;
                match self.live_driver(scope.route)? {
                    Some(driver) => driver,
                    None => self.start_driver(target, scope, pooled).await?,
                }
            }
        };
        // A socket that ended between lookup and registration serves no lane.
        let stream: Socket = Box::new(driver.register(key.clone()).ok_or(DialError::Saturated)?);
        Ok((stream, Binding { driver, key }))
    }

    /// The live socket of `route`. Retires idle sockets of other routes so a
    /// connection that changed Channel keeps at most its busy sockets.
    fn live_driver(&self, route: Digest) -> Result<Option<Arc<Driver>>, DialError> {
        let mut drivers = self.drivers.lock().unwrap();
        // Saturation falls back without recording the Channel as WS-incapable.
        if drivers.closed {
            return Err(DialError::Saturated);
        }
        drivers.live.retain(|driver| {
            let keep = driver.is_live() && (driver.route == route || driver.lane_count() > 0);
            if !keep {
                driver.stop.notify_one();
            }
            keep
        });
        Ok(drivers.live.iter().find(|d| d.route == route).cloned())
    }

    async fn start_driver(
        self: &Arc<Self>,
        target: &UpstreamWsTarget,
        scope: pool::Scope,
        pooled: bool,
    ) -> Result<Arc<Driver>, DialError> {
        let (socket, lease) = acquire_socket(target, scope, pooled).await?;
        let (send, commands) = mpsc::channel(usize::from(target.options.max_active_streams));
        let driver = Arc::new(Driver {
            route: scope.route,
            send,
            lanes: std::sync::Mutex::default(),
            next_lane: AtomicU64::new(0),
            closed: AtomicBool::new(false),
            retired: AtomicBool::new(false),
            close_frame: std::sync::Mutex::new(None),
            stop: tokio::sync::Notify::new(),
            anchors: std::sync::Mutex::default(),
            notices: self.notices.clone(),
        });
        tokio::spawn(drive(
            driver.clone(),
            socket,
            commands,
            Arc::downgrade(self),
            lease,
        ));
        let mut drivers = self.drivers.lock().unwrap();
        if drivers.closed {
            driver.stop.notify_one();
            return Err(DialError::Saturated);
        }
        drivers.live.push(driver.clone());
        Ok(driver)
    }
}

impl Drop for PreserveConnection {
    fn drop(&mut self) {
        if let Ok(drivers) = self.drivers.get_mut() {
            for driver in drivers.live.drain(..) {
                driver.stop.notify_one();
            }
        }
    }
}

async fn acquire_socket(
    target: &UpstreamWsTarget,
    scope: pool::Scope,
    pooled: bool,
) -> Result<(Socket, Option<pool::Lease>), DialError> {
    if pooled
        && let Some(checkout) = target
            .pool
            .checkout(
                scope,
                &target.channel_id,
                target.warm_floor(),
                target.options,
                pool::ContinuationQuery::default(),
                pool::CheckoutMode::DedicatedPreserve,
            )
            .await
    {
        target.pool.replenish(target, scope);
        return Ok((checkout.socket, Some(checkout.lease)));
    }
    let socket = match connect_with_turn_state(target, None).await {
        Ok(socket) => socket,
        Err(error) => {
            if pooled && matches!(error, DialError::Handshake(_)) {
                target.pool.failed(scope);
            }
            metrics::counter!("monoize_responses_transport_total", "path" => error.fallback_path())
                .increment(1);
            return Err(error);
        }
    };
    if !pooled {
        return Ok((socket, None));
    }
    target.pool.succeeded(scope.route);
    // The Channel permit stays with the socket until it closes; it is never parked.
    Ok(match target.pool.reserve(target) {
        Some(permit) => {
            let checkout = target.pool.attach(
                scope,
                pool::AttachMode::Single,
                socket,
                permit,
                Instant::now(),
                "preserve",
            );
            (checkout.socket, Some(checkout.lease))
        }
        None => (socket, None),
    })
}

/// A lane's registration on its connection's dedicated socket.
pub(super) struct Binding {
    driver: Arc<Driver>,
    /// The verbatim upstream `stream_id`; `None` omits it (default lane).
    pub(super) key: Option<String>,
}

impl Binding {
    pub(super) fn is_live(&self) -> bool {
        self.driver.is_live()
    }

    pub(super) fn serves(&self, route: Digest) -> bool {
        self.driver.route == route && self.driver.is_live()
    }

    /// Lets every lane of this socket continue a completed response.
    pub(super) fn publish(&self, anchor: Arc<pool::Anchor>) {
        let mut anchors = self.driver.anchors.lock().unwrap();
        anchors.retain(|known| known.public != anchor.public);
        if anchors.len() == MAX_ANCHORS {
            anchors.pop_front();
        }
        anchors.push_back(anchor);
    }

    pub(super) fn unpublish(&self, public: &str) {
        self.driver
            .anchors
            .lock()
            .unwrap()
            .retain(|anchor| anchor.public != public);
    }
}

enum Inbound {
    Frame(UpstreamFrame, ByteCharge),
    Overflow,
}

struct LaneInbox {
    generation: u64,
    tx: mpsc::Sender<Inbound>,
}

type Lanes = HashMap<Option<String>, LaneInbox>;

/// Shared state of one dedicated socket and its writer/reader task.
struct Driver {
    route: Digest,
    send: mpsc::Sender<mux::Command>,
    lanes: std::sync::Mutex<Lanes>,
    next_lane: AtomicU64,
    closed: AtomicBool,
    /// The downstream connection ended, so the last lane closes the socket.
    retired: AtomicBool,
    close_frame: std::sync::Mutex<Option<UpstreamCloseFrame>>,
    stop: tokio::sync::Notify,
    anchors: std::sync::Mutex<VecDeque<Arc<pool::Anchor>>>,
    notices: mpsc::Sender<Value>,
}

impl Driver {
    fn is_live(&self) -> bool {
        !self.closed.load(Ordering::Acquire)
    }

    fn lane_count(&self) -> usize {
        self.lanes.lock().unwrap().len()
    }

    /// A newer registration of the same key replaces (and ends) the older one.
    fn register(self: &Arc<Self>, key: Option<String>) -> Option<PreserveStream> {
        let mut lanes = self.lanes.lock().unwrap();
        if !self.is_live() {
            return None;
        }
        let generation = self.next_lane.fetch_add(1, Ordering::Relaxed);
        // One spare slot so an overflow notice always fits.
        let (tx, frames) = mpsc::channel(LANE_FRAMES + 1);
        lanes.insert(key.clone(), LaneInbox { generation, tx });
        Some(PreserveStream {
            driver: self.clone(),
            key,
            generation,
            frames,
        })
    }

    fn deregister(&self, key: &Option<String>, generation: u64) {
        let mut lanes = self.lanes.lock().unwrap();
        if lanes
            .get(key)
            .is_some_and(|lane| lane.generation == generation)
        {
            lanes.remove(key);
        }
        if lanes.is_empty() && self.retired.load(Ordering::Acquire) {
            self.stop.notify_one();
        }
    }

    fn close_frame(&self) -> Option<UpstreamCloseFrame> {
        if self.is_live() {
            return None;
        }
        self.close_frame.lock().unwrap().clone()
    }

    /// Records how the socket ended before lanes observe their end of stream.
    fn finish(&self, frame: Option<UpstreamCloseFrame>) {
        *self.close_frame.lock().unwrap() = frame;
        let mut lanes = self.lanes.lock().unwrap();
        self.closed.store(true, Ordering::Release);
        lanes.clear();
    }

    fn route_frame(&self, frame: UpstreamFrame) {
        let mut lanes = self.lanes.lock().unwrap();
        let parsed = frame
            .binary
            .is_none()
            .then(|| serde_json::from_str::<Value>(&frame.text));
        let mut value = match parsed {
            Some(Ok(Value::Object(value))) => value,
            // Binary or malformed frames carry no lane; the default lane owns them.
            _ => {
                if let Some(key) = unscoped_lane(&lanes) {
                    deliver(&mut lanes, &key, frame);
                }
                return;
            }
        };
        match value.shift_remove("stream_id") {
            Some(Value::String(id)) => {
                let key = Some(id);
                if !lanes.contains_key(&key) {
                    return;
                }
                let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
                let hot_kind = if value.contains_key("response") {
                    None
                } else {
                    hot_midstream_event_static(kind)
                };
                let value = Value::Object(value);
                let text = serde_json::to_string(&value).expect("event JSON");
                let parsed = hot_kind.is_none().then(|| Box::new(value));
                let frame = UpstreamFrame {
                    text,
                    hot_kind,
                    parsed,
                    binary: None,
                };
                deliver(&mut lanes, &key, frame);
            }
            Some(_) => {}
            None => {
                // Named lanes always carry their `stream_id`, so an unscoped
                // error belongs to the default lane or to the whole connection.
                if !lanes.contains_key(&None)
                    && value.get("type").and_then(Value::as_str) == Some("error")
                {
                    if self.notices.try_send(Value::Object(value)).is_err() {
                        metrics::counter!("monoize_responses_ws_slow_streams_total").increment(1);
                    }
                    return;
                }
                let frame = UpstreamFrame {
                    parsed: Some(Box::new(Value::Object(value))),
                    ..frame
                };
                if let Some(key) = unscoped_lane(&lanes) {
                    deliver(&mut lanes, &key, frame);
                }
            }
        }
    }
}

/// The lane that owns frames without a `stream_id`: the default lane, else a sole lane.
fn unscoped_lane(lanes: &Lanes) -> Option<Option<String>> {
    if lanes.contains_key(&None) {
        return Some(None);
    }
    let mut keys = lanes.keys();
    match (keys.next(), keys.next()) {
        (Some(key), None) => Some(key.clone()),
        _ => None,
    }
}

fn deliver(lanes: &mut Lanes, key: &Option<String>, frame: UpstreamFrame) {
    let Some(lane) = lanes.get(key) else {
        return;
    };
    let bytes = frame.text.capacity()
        + frame.binary.as_ref().map_or(0, bytes::Bytes::len)
        + frame.parsed.as_deref().map_or(0, resident_value)
        + 128;
    let delivered = lane.tx.capacity() > 1
        && queue_credit(bytes)
            .is_some_and(|credit| lane.tx.try_send(Inbound::Frame(frame, credit)).is_ok());
    if !delivered {
        metrics::counter!("monoize_responses_ws_slow_streams_total").increment(1);
        let _ = lane.tx.try_send(Inbound::Overflow);
        lanes.remove(key);
    }
}

async fn drive(
    driver: Arc<Driver>,
    mut socket: Socket,
    mut commands: mpsc::Receiver<mux::Command>,
    owner: Weak<PreserveConnection>,
    lease: Option<pool::Lease>,
) {
    let local = loop {
        tokio::select! {
            biased;
            () = driver.stop.notified() => break true,
            command = commands.recv() => {
                let Some(command) = command else { break true };
                if command.begin_write() && command.write_to(&mut socket).await {
                    break false;
                }
            }
            next = socket.next_frame() => match next {
                Ok(Some(frame)) => driver.route_frame(frame),
                Ok(None) | Err(_) => break false,
            },
        }
    };
    let frame = (!local).then(|| {
        socket
            .take_close_frame()
            .unwrap_or_else(UpstreamCloseFrame::abnormal)
    });
    driver.finish(frame.clone());
    if let Some(frame) = frame
        && let Some(owner) = owner.upgrade()
    {
        owner.publish_close(frame);
    }
    drop(commands);
    let _ = timeout(Duration::from_secs(1), socket.close()).await;
    // The Channel permit returns only after the socket closed.
    drop(lease);
}

/// One lane's view of the dedicated socket. Its frames carry the lane's
/// verbatim `stream_id` upstream and arrive with it removed.
struct PreserveStream {
    driver: Arc<Driver>,
    key: Option<String>,
    generation: u64,
    frames: mpsc::Receiver<Inbound>,
}

impl PreserveStream {
    async fn submit(
        &self,
        text: String,
        write_timeout: Duration,
        is_create: bool,
    ) -> Result<(), SendCreateError> {
        mux::submit_command(
            &self.driver.send,
            (0, 0),
            text,
            write_timeout,
            is_create,
            |_| {},
        )
        .await
    }
}

impl Drop for PreserveStream {
    fn drop(&mut self) {
        self.driver.deregister(&self.key, self.generation);
    }
}

#[async_trait]
impl ResponsesWsSession for PreserveStream {
    /// Steering and interruption name their response, so the upstream routes
    /// them without a `stream_id`, exactly as a native client sends them.
    async fn send_text(&mut self, text: String) -> Result<(), String> {
        let write_timeout = super::write_timeout(30_000, text.len());
        self.submit(text, write_timeout, false)
            .await
            .map_err(|err| match err {
                SendCreateError::BeforeWrite(msg) | SendCreateError::Uncertain(msg) => msg,
            })
    }

    /// `text` already carries this lane's `stream_id` from `open::encode_create`.
    async fn send_create(
        &mut self,
        text: String,
        write_timeout: Duration,
    ) -> Result<(), SendCreateError> {
        self.submit(text, write_timeout, true).await
    }

    async fn next_text(&mut self) -> Result<Option<String>, String> {
        match self.next_frame().await? {
            Some(frame) if frame.binary.is_some() => {
                Err("upstream WebSocket sent a binary frame".into())
            }
            frame => Ok(frame.map(|frame| frame.text)),
        }
    }

    async fn next_frame(&mut self) -> Result<Option<UpstreamFrame>, String> {
        match self.frames.recv().await {
            Some(Inbound::Frame(frame, _credit)) => Ok(Some(frame)),
            Some(Inbound::Overflow) => {
                Err("WebSocket stream receive queue exceeded its byte budget".into())
            }
            None => Ok(None),
        }
    }

    async fn close(&mut self) {
        self.frames.close();
        self.driver.deregister(&self.key, self.generation);
    }

    fn take_close_frame(&mut self) -> Option<UpstreamCloseFrame> {
        self.driver.close_frame()
    }
}
