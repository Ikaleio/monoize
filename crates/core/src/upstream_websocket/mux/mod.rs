mod anchors;
mod driver;
mod scheduler;
mod table;

pub(super) use anchors::Loss;
pub(super) use scheduler::headroom;
use scheduler::{HubPlacement, Table};
pub(super) use table::Command;
use table::{BoundSlot, CMD_CANCELLED, CMD_PENDING, CMD_WRITING, HubCore, Lane, Packet, QUEUED};

use super::*;
use driver::drive;
use history::Digest;
use pool::{Anchor, ParentMatch, Socket};
use std::sync::Weak;
use std::sync::atomic::AtomicUsize;
use tokio::sync::{OwnedSemaphorePermit, oneshot};
use tokio::time::Instant;

#[derive(Clone, Copy)]
pub(in crate::upstream_websocket) struct ParentSlot {
    pub slot: (usize, u64),
    pub reuse_slot: bool,
}

pub(super) struct Hub {
    pub route: Digest,
    parent_route: Digest,
    pub static_route: Digest,
    pub has_dynamic_affinity: bool,
    pub born: Instant,
    core: Arc<HubCore>,
    send: mpsc::Sender<Command>,
}

/// Active `stream_id` registration on a `Hub`. Sole owner of returning the
/// `(id, slot_gen)` slot to `in_use` (or quarantining it if no upstream terminal
/// was confirmed before drop).
pub(super) struct Registration {
    core: Arc<HubCore>,
    id: usize,
    slot_gen: u64,
    active: Option<OwnedSemaphorePermit>,
}

impl Registration {
    pub fn id(&self) -> usize {
        self.id
    }

    /// The upstream lane and the generation of this turn on it.
    pub fn slot(&self) -> (usize, u64) {
        (self.id, self.slot_gen)
    }

    pub fn finished(&mut self) {
        self.active = None;
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        self.core.release_slot(self.id, self.slot_gen);
    }
}

/// Held by a lane pinned to a `Hub` between turns. Keeps the hub on the
/// session idle TTL even when fork anchors are not published to it.
pub(super) struct HubPin {
    core: Arc<HubCore>,
}

impl Drop for HubPin {
    fn drop(&mut self) {
        self.core.unpin();
    }
}

impl Hub {
    pub fn is_confirmed_mux(&self) -> bool {
        self.core.is_confirmed_mux()
    }

    pub fn is_retiring(&self) -> bool {
        self.core.is_retiring()
    }

    /// Lock-free check: never acquires `table` so `WsPool` can inspect hubs
    /// under `book` without risking `book <-> table` lock-order inversion.
    pub fn send_closed(&self) -> bool {
        self.core.is_closed() || self.send.is_closed()
    }

    /// Retires this hub from new checkouts without aborting in-flight turns.
    pub fn close(&self) {
        self.core.close();
    }

    /// Lock-free count of currently active generating lanes on this Hub.
    pub fn active_lanes(&self) -> usize {
        self.core.active_lanes()
    }

    pub fn max_active(&self) -> usize {
        self.core.max_active
    }

    pub fn placement(&self, scope: Option<&pool::Scope>) -> HubPlacement {
        self.core.placement(self.send.is_closed(), scope)
    }

    pub fn has_fresh_room(&self) -> bool {
        let HubPlacement { permits, loss, .. } = self.placement(None);
        loss.is_some_and(|loss| loss < Loss::Much)
            && (permits == self.max_active() || permits > headroom(self.max_active()))
    }

    /// Counts a fork that the upstream refused. True once that is no accident.
    pub fn refuse_fork(&self) -> bool {
        self.core.refuse_fork()
    }

    pub fn can_accept(&self, route: Digest, age: Duration) -> bool {
        self.route == route
            && !self.send_closed()
            && self.born.elapsed() < age
            && !self.is_retiring()
    }

    pub fn can_continue(&self, scope: &pool::Scope, age: Duration) -> bool {
        (self.route == scope.route || self.parent_route == scope.parent_route)
            && self.can_accept(self.route, age)
    }

    pub fn pin(&self) -> HubPin {
        self.core.pin();
        HubPin {
            core: self.core.clone(),
        }
    }

    /// Records the completed response lane `slot` now caches upstream.
    /// `anchor` makes it resolvable by other lanes; `parent` is the lane slot
    /// holding the response it extends.
    pub fn record_response(
        &self,
        slot: (usize, u64),
        scope: &pool::Scope,
        anchor: Option<Arc<Anchor>>,
        parent: Option<(usize, u64)>,
        cached_bytes: usize,
    ) {
        if !self.send_closed() {
            self.core
                .record_response(slot, scope, anchor, parent, cached_bytes);
        }
    }

    pub fn forget_response(&self, slot: (usize, u64)) {
        self.core.forget_response(slot);
    }

    /// Whether lane `slot` still caches the response of that turn upstream.
    pub fn holds_response(&self, slot: (usize, u64)) -> bool {
        !self.send_closed() && self.core.holds_response(slot)
    }

    pub fn unpublish_anchor(&self, identity: Option<Digest>, public_id: &str) {
        if let Some(identity) = identity {
            self.core.unpublish_anchor(identity, public_id);
        }
    }

    pub fn start(
        socket: Socket,
        permit: OwnedSemaphorePermit,
        scope: pool::Scope,
        born: Instant,
        pool: Weak<WsPool>,
        options: ResponsesOptions,
    ) -> (Arc<Self>, Socket, Registration) {
        static LAYOUT: std::sync::Once = std::sync::Once::new();
        LAYOUT.call_once(|| {
            tracing::debug!(
                hub_bytes = size_of::<Hub>(),
                hub_core_bytes = size_of::<HubCore>(),
                table_bytes = size_of::<Table>(),
                packet_bytes = size_of::<Packet>(),
                stream_bytes = size_of::<Stream>(),
                mux_lane_bytes = size_of::<Lane>(),
                "Responses WS mux inline layout"
            )
        });
        let core = HubCore::new(scope.route, born, options);
        let (send, commands) = mpsc::channel(core.max_active);
        let hub = Arc::new(Self {
            route: scope.route,
            parent_route: scope.parent_route,
            static_route: scope.static_route,
            has_dynamic_affinity: scope.has_dynamic_affinity,
            born,
            core: core.clone(),
            send,
        });
        // Bind the initial lane directly on the fresh table/semaphore rather
        // than routing through `open()` (which enforces `is_retiring()`), so a
        // slow handshake or tight `max_pool_age` can never panic under `book`.
        let active = hub.core.try_acquire_permit().expect("fresh hub capacity");
        let bound = hub
            .core
            .bind_slot(&scope, None, false)
            .expect("fresh hub slot");
        let (stream, registration) = hub.register(bound, active);
        tokio::spawn(drive(socket, permit, core, commands, pool));
        (hub, stream, registration)
    }

    pub fn parent(
        &self,
        history: &History,
        previous: Option<&str>,
        scope: &pool::Scope,
        exclusive: bool,
    ) -> Option<ParentMatch> {
        self.core
            .resolve_parent(history, previous, scope, exclusive)
    }

    fn register(&self, bound: BoundSlot, active: OwnedSemaphorePermit) -> (Socket, Registration) {
        let BoundSlot {
            id,
            slot_gen,
            frames,
            queued,
        } = bound;
        let stream = Stream {
            id,
            slot_gen,
            frames,
            queued,
            send: self.send.clone(),
            core: self.core.clone(),
        };
        (
            Box::new(stream),
            Registration {
                core: self.core.clone(),
                active: Some(active),
                id,
                slot_gen,
            },
        )
    }

    pub fn try_claim_exclusive_parent(
        &self,
        scope: &pool::Scope,
        parent: &ParentMatch,
    ) -> Option<(Socket, Registration)> {
        if self.send_closed() || self.is_retiring() {
            return None;
        }
        let active = self.core.try_acquire_permit()?;
        let bound = self.core.bind_slot(scope, parent.parent_slot(true), true)?;
        Some(self.register(bound, active))
    }

    /// `evict` allows to overwrite a response that somebody is likely to continue.
    pub fn open(&self, scope: &pool::Scope, evict: bool) -> Option<(Socket, Registration)> {
        if self.send_closed() || self.is_retiring() {
            return None;
        }
        let active = self.core.try_acquire_permit()?;
        Some(self.register(self.core.bind_slot(scope, None, evict)?, active))
    }

    pub async fn acquire_slot(
        &self,
        scope: &pool::Scope,
        wait: Option<Duration>,
        parent: Option<ParentSlot>,
    ) -> Option<(Socket, Registration)> {
        if self.send_closed() || self.is_retiring() {
            return None;
        }
        let active = self.core.acquire_permit(wait).await?;
        if self.send_closed() || self.is_retiring() {
            return None;
        }
        let bound = self.core.bind_slot(scope, parent, parent.is_some())?;
        Some(self.register(bound, active))
    }
}

struct Stream {
    id: usize,
    slot_gen: u64,
    frames: mpsc::Receiver<Packet>,
    queued: Arc<AtomicUsize>,
    send: mpsc::Sender<Command>,
    core: Arc<HubCore>,
}

/// Sets the `stream_id` of a client control frame (interrupt, steer) to `id`.
pub(super) fn tag_control_object(id: &str, text: String) -> Result<String, String> {
    let mut value: Value =
        serde_json::from_str(&text).map_err(|e| format!("invalid WS object: {e}"))?;
    let object = value
        .as_object_mut()
        .ok_or_else(|| "invalid WS object".to_string())?;
    object.insert("stream_id".to_string(), Value::String(id.to_owned()));
    serde_json::to_string(&value).map_err(|e| e.to_string())
}

impl Command {
    /// Claims the command for the writer. False when its sender gave up first.
    pub(in crate::upstream_websocket) fn begin_write(&self) -> bool {
        !self.sent.is_closed()
            && self
                .state
                .compare_exchange(
                    CMD_PENDING,
                    CMD_WRITING,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                )
                .is_ok()
    }

    /// Writes a claimed command and reports the outcome to its sender.
    /// Returns true when the socket failed and must be dropped.
    pub(in crate::upstream_websocket) async fn write_to(self, socket: &mut Socket) -> bool {
        let result = timeout(self.write_timeout, socket.send_text(self.text))
            .await
            .unwrap_or_else(|_| Err("upstream WS write timed out".into()));
        let failed = result.is_err();
        let _ = self.sent.send(result);
        failed
    }
}

/// Queues one frame for a physical socket's writer task and waits for its
/// write. `queued` runs once the writer task accepted the frame.
pub(super) async fn submit_command(
    send: &mpsc::Sender<Command>,
    (stream_id, slot_gen): (usize, u64),
    text: String,
    write_timeout: Duration,
    is_create: bool,
    queued: impl FnOnce(u64),
) -> Result<(), SendCreateError> {
    let wire_bytes = text.len() as u64;
    let deadline = Instant::now() + write_timeout;
    let credit =
        match tokio::time::timeout_at(deadline, super::wait_upstream_send_credit(text.capacity()))
            .await
        {
            Ok(Some(credit)) => credit,
            Ok(None) => {
                return Err(SendCreateError::BeforeWrite(
                    "upstream WS create exceeds shared queue budget".into(),
                ));
            }
            Err(_) => {
                return Err(SendCreateError::BeforeWrite(
                    "upstream WS send queue backpressure timed out".into(),
                ));
            }
        };
    let state = Arc::new(AtomicU8::new(CMD_PENDING));
    let (sent, ack) = oneshot::channel();
    let cmd = Command {
        stream_id,
        slot_gen,
        is_create,
        text,
        write_timeout,
        state: state.clone(),
        sent,
        _credit: credit,
    };
    match tokio::time::timeout_at(deadline, send.send(cmd)).await {
        Ok(Ok(())) => queued(wire_bytes),
        Ok(Err(_)) => {
            return Err(SendCreateError::BeforeWrite(
                "upstream WS writer unavailable".into(),
            ));
        }
        Err(_) => {
            return Err(SendCreateError::BeforeWrite(
                "upstream WS writer queue timed out before send".into(),
            ));
        }
    }
    match tokio::time::timeout_at(deadline, ack).await {
        Ok(Ok(Ok(()))) => Ok(()),
        Ok(Ok(Err(err))) => {
            if state.load(Ordering::Acquire) == CMD_WRITING {
                Err(SendCreateError::Uncertain(err))
            } else {
                Err(SendCreateError::BeforeWrite(err))
            }
        }
        Ok(Err(_)) => Err(classify_cancelled_send(
            &state,
            "upstream WS writer closed before send",
            "upstream WS writer disconnected",
        )),
        Err(_) => Err(classify_cancelled_send(
            &state,
            "upstream WS writer timed out before send",
            "upstream WebSocket write timed out",
        )),
    }
}

fn classify_cancelled_send(
    state: &AtomicU8,
    before_msg: &str,
    uncertain_msg: &str,
) -> SendCreateError {
    if state
        .compare_exchange(
            CMD_PENDING,
            CMD_CANCELLED,
            Ordering::AcqRel,
            Ordering::Acquire,
        )
        .is_ok()
    {
        SendCreateError::BeforeWrite(before_msg.into())
    } else {
        SendCreateError::Uncertain(uncertain_msg.into())
    }
}

impl Stream {
    fn release_charge(&self, charge: u32) {
        let n = charge as usize;
        self.queued.fetch_sub(n, Ordering::Relaxed);
        QUEUED.fetch_sub(n, Ordering::Relaxed);
    }

    fn drain_frames(&mut self) {
        self.frames.close();
        while let Ok(packet) = self.frames.try_recv() {
            if let Packet::Frame { charge, .. } = packet {
                self.release_charge(charge);
            }
        }
    }

    async fn send_frame(
        &mut self,
        text: String,
        write_timeout: Duration,
        count_turn: bool,
    ) -> Result<(), SendCreateError> {
        let core = &self.core;
        submit_command(
            &self.send,
            (self.id, self.slot_gen),
            text,
            write_timeout,
            count_turn,
            |bytes| core.record_sent(bytes, count_turn),
        )
        .await
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.drain_frames();
    }
}

#[async_trait]
impl ResponsesWsSession for Stream {
    async fn send_text(&mut self, text: String) -> Result<(), String> {
        let tagged = tag_control_object(&self.id.to_string(), text)?;
        let write_timeout = super::write_timeout(30_000, tagged.len());
        self.send_frame(tagged, write_timeout, false)
            .await
            .map_err(|err| match err {
                SendCreateError::BeforeWrite(msg) | SendCreateError::Uncertain(msg) => msg,
            })
    }

    /// `text` is already structurally serialized with this registration's `stream_id`
    /// by `open::encode_create` / `finish_create`.
    async fn send_create(
        &mut self,
        text: String,
        write_timeout: Duration,
    ) -> Result<(), SendCreateError> {
        self.send_frame(text, write_timeout, true).await
    }

    async fn next_text(&mut self) -> Result<Option<String>, String> {
        Ok(self.next_frame().await?.map(|frame| frame.text))
    }

    async fn next_frame(&mut self) -> Result<Option<UpstreamFrame>, String> {
        match self.frames.recv().await {
            Some(Packet::Frame {
                text,
                hot_kind,
                parsed,
                charge,
            }) => {
                self.release_charge(charge);
                Ok(Some(UpstreamFrame {
                    text,
                    hot_kind,
                    parsed,
                    binary: None,
                }))
            }
            Some(Packet::Overflow) => {
                Err("WebSocket stream receive queue exceeded its byte budget".into())
            }
            None => Ok(None),
        }
    }

    async fn close(&mut self) {
        self.drain_frames();
    }
}

#[cfg(test)]
mod tests {
    use super::table::soft_turns_limit;
    use super::*;

    #[test]
    fn soft_turns_limit_preserves_proportional_headroom_for_small_limits() {
        assert_eq!(soft_turns_limit(1), 1);
        assert_eq!(soft_turns_limit(5), 4);
        assert_eq!(soft_turns_limit(20), 16);
        assert_eq!(soft_turns_limit(64), 52);
        assert_eq!(soft_turns_limit(100), 80);
        assert_eq!(soft_turns_limit(8192), 8128);
    }

    #[test]
    fn tag_control_object_produces_valid_non_duplicate_json() {
        let tagged = tag_control_object(
            "3",
            r#"{"type":"response.interrupt","stream_id":"old"}"#.into(),
        )
        .expect("tagged");
        let parsed: Value = serde_json::from_str(&tagged).expect("valid json");
        assert_eq!(parsed["stream_id"], "3");
        assert_eq!(parsed["type"], "response.interrupt");

        let empty = tag_control_object("7", " { } ".into()).expect("empty obj");
        let parsed: Value = serde_json::from_str(&empty).expect("valid json");
        assert_eq!(parsed["stream_id"], "7");
    }
}
