mod connection;
use connection::*;
mod transcript;
pub(crate) use transcript::WsUrpPrefix;
use transcript::*;
mod entry_cache;
use entry_cache::*;
mod frame;
use frame::WsFrame;
mod lane;
use lane::*;
mod turn;
use turn::*;
mod bridge;
use bridge::*;
mod controls;
use controls::*;
mod errors;
use errors::*;
// Credits live through acceptance/pending/successor handling, not just recv().
// The reader must never block controls on a busy generating lane.
#[derive(Clone)]
struct SteerSender {
    tx: mpsc::Sender<Value>,
    credits: Arc<StdMutex<Vec<crate::upstream_websocket::ByteCharge>>>,
}

impl SteerSender {
    fn send(&self, input: Value) -> Result<(), ()> {
        let mut credits = self.credits.lock().map_err(|_| ())?;
        if credits.len() >= 32 {
            return Err(());
        }
        let bytes = crate::upstream_websocket::resident_value(&input) + 128;
        let credit = crate::upstream_websocket::queue_credit(bytes).ok_or(())?;
        self.tx.try_send(input).map_err(|_| ())?;
        credits.push(credit);
        Ok(())
    }
}
use super::*;
use crate::monoize_routing::ResponsesWsMode;
use crate::upstream_websocket::WireSocket;
use crate::upstream_websocket::{
    PreserveConnection, ResponsesWsControl, ResponsesWsLane, ResponsesWsRelay, ResponsesWsTurn,
    ResponsesWsTurnState, UPSTREAM_KIND_WEBSOCKET, UpstreamCloseFrame,
};
use axum::extract::State;
use axum::extract::ws::WebSocketUpgrade;
use axum::response::IntoResponse;
use futures_util::StreamExt;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Mutex as StdMutex;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::{Semaphore, mpsc, watch};
use tokio_tungstenite::tungstenite::Message;

struct ReadyBody {
    event: Map<String, Value>,
    payload: Option<Arc<crate::payload::Payload>>,
    _credit: crate::upstream_websocket::ByteCharge,
}

enum QueuedBody {
    Ready(Box<ReadyBody>),
    Stored(Snapshot, Option<Arc<crate::payload::Payload>>),
}

struct LaneJob {
    append: bool,
    body: QueuedBody,
    /// What the client sent before the `input` of a body that lacks it.
    known: Option<ItemHistory>,
    bytes: usize,
}

/// WS4a: per-connection concurrency and named-lane bounds.
/// Aligned to 32 (matching `MAX_NAMED_LANES` and `upstream_websocket::mux::MAX_ACTIVE`)
/// so a multiplexed upstream Monoize hub using slots "1".."32" never stalls turns 17..32.
const MAX_GENERATING_TURNS: usize = 32;
const MAX_NAMED_LANES: usize = 32;
const MAX_CONNECTION_ENTRIES: usize = 4096;
const MAX_STREAM_ID_LEN: usize = 256;
/// WS15a: bound on each downstream write and on the final close.
const WRITE_DEADLINE: std::time::Duration = std::time::Duration::from_secs(30);
/// Upper bound on waiting for active sibling lanes to finish during graceful quota drain.
const GRACEFUL_DRAIN_DEADLINE: std::time::Duration = std::time::Duration::from_secs(60);
const FIRST_EVENT_MESSAGE: &str =
    "Expected a 'response.create' message as the first websocket event.";

#[derive(Clone, Copy, Debug)]
struct ResponsesWebsocketLimits {
    message_max_bytes: usize,
    connection_max_bytes: usize,
    max_turns: usize,
    history_max_items: usize,
    history_max_bytes: usize,
    sse_frame_max_bytes: usize,
    sse_buffer_max_bytes: usize,
    max_age_secs: usize,
}

impl ResponsesWebsocketLimits {
    fn current() -> Self {
        let o = crate::runtime_settings::current();
        Self {
            message_max_bytes: o.responses_ws_message_max_bytes,
            connection_max_bytes: o.responses_ws_connection_max_bytes,
            max_turns: o.responses_ws_max_turns,
            history_max_items: o.responses_ws_history_max_items,
            history_max_bytes: o.responses_ws_history_max_bytes,
            sse_frame_max_bytes: o.responses_ws_sse_frame_max_bytes,
            sse_buffer_max_bytes: o.responses_ws_sse_buffer_max_bytes,
            max_age_secs: o.responses_ws_max_age_secs,
        }
    }

    fn fits(&self, items: usize, bytes: usize) -> bool {
        items <= self.history_max_items && bytes <= self.history_max_bytes
    }
}

/// `None` is the default lane; `Some(name)` a named `stream_id` lane (WS4a).
type LaneKey = Option<String>;

use crate::payload::Snapshot;
use crate::upstream_websocket::save_ws_snapshot;
use crate::urp::FileScope;

struct ActiveTurn {
    public_id: String,
    previous_id: Option<String>,
    control: Arc<watch::Sender<ResponsesWsControl>>,
    steer: SteerSender,
    state: Arc<ResponsesWsTurnState>,
}

struct OutboundWaitGuard<'a>(&'a std::sync::atomic::AtomicUsize);
impl Drop for OutboundWaitGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(super) struct OutboundBudget {
    cap: usize,
    queued: std::sync::atomic::AtomicUsize,
    waiters: std::sync::atomic::AtomicUsize,
    space: tokio::sync::Notify,
}

impl OutboundBudget {
    pub(super) fn new(cap: usize) -> Self {
        Self {
            cap: cap.max(1),
            queued: std::sync::atomic::AtomicUsize::new(0),
            waiters: std::sync::atomic::AtomicUsize::new(0),
            space: tokio::sync::Notify::new(),
        }
    }

    #[inline]
    pub(super) fn charge_for(&self, len: usize) -> u32 {
        len.clamp(1, self.cap).min(u32::MAX as usize) as u32
    }

    #[inline]
    pub(super) fn try_reserve(&self, charge: u32) -> bool {
        let n = charge as usize;
        self.queued
            .try_update(Ordering::AcqRel, Ordering::Acquire, |q| {
                q.checked_add(n).filter(|&next| next <= self.cap)
            })
            .is_ok()
    }

    pub(super) async fn reserve(&self, charge: u32) {
        if self.try_reserve(charge) {
            return;
        }
        self.waiters.fetch_add(1, Ordering::AcqRel);
        let _guard = OutboundWaitGuard(&self.waiters);
        loop {
            let notified = self.space.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.try_reserve(charge) {
                return;
            }
            notified.await;
        }
    }

    #[inline]
    pub(super) fn release(&self, charge: u32) {
        self.queued.fetch_sub(charge as usize, Ordering::AcqRel);
        if self.waiters.load(Ordering::Acquire) > 0 {
            self.space.notify_waiters();
        }
    }
}

struct Connection {
    state: Gateway,
    headers: HeaderMap,
    connection_request_id: String,
    outbound: mpsc::Sender<(Message, u32)>,
    outbound_budget: Arc<OutboundBudget>,
    principal: crate::keyed_hash::Digest,
    connection_id: [u8; 16],
    v1: AtomicBool,
    closed: AtomicBool,
    draining: AtomicBool,
    entries: Arc<StdMutex<EntryCache>>,
    publishing: StdMutex<HashMap<String, watch::Sender<()>>>,
    /// WS8a: lane creation order for `item_reference` resolution.
    lane_order: StdMutex<HashMap<LaneKey, usize>>,
    /// WS5a: request models whose responses contained reasoning items.
    active: StdMutex<HashMap<LaneKey, ActiveTurn>>,
    generating: Arc<Semaphore>,
    /// WS14: started turns; rejected events never count.
    accepted_turns: std::sync::atomic::AtomicUsize,
    /// Wakes the reader when a lane ends the connection (WS15).
    shutdown: tokio::sync::Notify,
    /// Wakes the reader to stop admitting new turns while active siblings drain.
    drain_notify: tokio::sync::Notify,
    /// WS2g: observed by upstream feeders after their turn left `active`.
    lifetime: watch::Sender<bool>,
    /// API-key mode fixed at the upgrade; `ForceNamed` binds every turn to preserve.
    responses_ws_mode: ResponsesWsMode,
    /// The connection's dedicated upstream handle; closed with the downstream.
    preserve_connection: Arc<PreserveConnection>,
    /// The upstream close the downstream close must mirror; the first one wins.
    close_frame: StdMutex<Option<UpstreamCloseFrame>>,
}

impl Connection {
    /// Whose conversations a bookmark may continue. A client that names its session can also do so
    /// on its next connection.
    fn bookmark_scope(&self) -> crate::keyed_hash::Digest {
        let session = extract_client_session_id(&self.headers);
        let other = session.is_none().then_some(self.connection_id);
        crate::upstream_websocket::policy_digest(&("ws_input", self.principal, session, other))
    }

    fn lane_digest(&self, lane: &LaneKey) -> crate::keyed_hash::Digest {
        crate::upstream_websocket::policy_digest(&("ws_decoded", self.connection_id, lane))
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    fn is_draining(&self) -> bool {
        self.draining.load(Ordering::Acquire)
    }

    fn start_drain(&self) {
        // The reader is the only waiter. A stored permit survives a reader
        // that is busy with a message when the drain starts.
        if !self.draining.swap(true, Ordering::AcqRel) {
            self.drain_notify.notify_one();
        }
    }

    /// Mirrors an upstream close downstream after the active turns end.
    fn close_with(&self, frame: UpstreamCloseFrame) {
        if let Ok(mut slot) = self.close_frame.lock()
            && slot.is_none()
        {
            *slot = Some(frame);
        }
        self.start_drain();
    }

    fn take_close_frame(&self) -> Option<UpstreamCloseFrame> {
        self.close_frame
            .lock()
            .ok()
            .and_then(|mut slot| slot.take())
    }

    fn mark_closed(&self) {
        self.closed.store(true, Ordering::Release);
        self.lifetime.send_replace(true);
    }

    fn is_v1(&self) -> bool {
        self.v1.load(Ordering::Acquire)
    }

    async fn send_text(&self, text: String) -> bool {
        self.enqueue(Message::Text(text.into())).await
    }

    /// Relays an upstream binary frame verbatim; it cannot carry a `stream_id`.
    async fn send_binary(&self, bytes: bytes::Bytes) -> bool {
        self.enqueue(Message::Binary(bytes)).await
    }

    async fn enqueue(&self, message: Message) -> bool {
        let charge = self.outbound_budget.charge_for(message.len());
        let item = (message, charge);
        if self.outbound_budget.try_reserve(charge) {
            match self.outbound.try_send(item) {
                Ok(()) => return true,
                Err(tokio::sync::mpsc::error::TrySendError::Full(item)) => {
                    let deadline = tokio::time::Instant::now() + WRITE_DEADLINE;
                    if matches!(
                        tokio::time::timeout_at(deadline, self.outbound.send(item)).await,
                        Ok(Ok(()))
                    ) {
                        return true;
                    }
                }
                Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {}
            }
            self.outbound_budget.release(charge);
            self.mark_closed();
            self.shutdown.notify_one();
            return false;
        }
        let deadline = tokio::time::Instant::now() + WRITE_DEADLINE;
        if tokio::time::timeout_at(deadline, self.outbound_budget.reserve(charge))
            .await
            .is_ok()
        {
            if matches!(
                tokio::time::timeout_at(deadline, self.outbound.send(item)).await,
                Ok(Ok(()))
            ) {
                return true;
            }
            self.outbound_budget.release(charge);
        }
        self.mark_closed();
        self.shutdown.notify_one();
        false
    }

    /// WS4a: tags `stream_id` for named lanes and queues the text frame using
    /// per-connection bounded backpressure isolated from upstream mux queues.
    async fn send(&self, lane: &LaneKey, mut value: Value) -> bool {
        // The terminal may reach the peer before the stream task exits. A
        // sibling naming its id must wait for the history + steer commit.
        if matches!(
            value.get("type").and_then(Value::as_str),
            Some(
                "response.completed"
                    | "response.done"
                    | "response.incomplete"
                    | "response.cancelled"
            )
        ) && let Some(id) = value.pointer("/response/id").and_then(Value::as_str)
            && let Ok(mut pending) = self.publishing.lock()
        {
            pending.insert(id.to_owned(), watch::channel(()).0);
        }
        if let (Some(stream_id), Some(object)) = (lane, value.as_object_mut()) {
            object.insert("stream_id".to_string(), Value::String(stream_id.clone()));
        }
        let text = serde_json::to_string(&value).expect("event JSON");
        drop(value);
        self.send_text(text).await
    }

    async fn send_error(&self, lane: &LaneKey, error: WsError) -> bool {
        self.send(lane, error.frame()).await
    }

    fn active_parent_ids(&self) -> std::collections::HashSet<String> {
        let Ok(active) = self.active.lock() else {
            return std::collections::HashSet::new();
        };
        active
            .values()
            .filter_map(|turn| turn.previous_id.clone())
            .collect()
    }

    fn set_entry(&self, entry: CacheEntry) {
        let protected = self.active_parent_ids();
        let mut retired = Vec::new();
        {
            let Ok(mut entries) = self.entries.lock() else {
                return;
            };
            entries.insert(entry, &protected, &mut retired);
        }
        // Last reference may close a spool file. Never do that under the cache lock.
        drop(retired);
    }

    fn clear_lane_appendable(&self, lane: &LaneKey) {
        if let Ok(mut entries) = self.entries.lock() {
            entries.clear_lane_appendable(lane);
        }
    }

    fn get_entry(
        &self,
        public_id: &str,
        session: Option<crate::keyed_hash::Digest>,
    ) -> Result<Option<Arc<CacheEntry>>, WsError> {
        let mut entries = self.entries.lock().map_err(|_| WsError::history_limit())?;
        Ok(entries.get_for_session(public_id, session))
    }

    fn get_appendable_entry(&self, lane: &LaneKey) -> Result<Option<Arc<CacheEntry>>, WsError> {
        let mut entries = self.entries.lock().map_err(|_| WsError::history_limit())?;
        Ok(entries.get_appendable(lane))
    }

    fn update_entry_history(
        &self,
        public_id: &str,
        session: Option<crate::keyed_hash::Digest>,
        history: ItemHistory,
    ) {
        let protected = self.active_parent_ids();
        let mut retired = Vec::new();
        let unused = {
            let Ok(mut entries) = self.entries.lock() else {
                return;
            };
            entries.update_history(public_id, session, history, &protected, &mut retired)
        };
        // Last reference may close a spool file. Never do that under the cache lock.
        drop(unused);
        drop(retired);
    }

    fn remove_entry(
        &self,
        lane: &LaneKey,
        public_id: &str,
        session: Option<crate::keyed_hash::Digest>,
    ) {
        let retired = self
            .entries
            .lock()
            .ok()
            .and_then(|mut entries| entries.remove_by_id(lane, public_id, session));
        drop(retired);
    }

    /// The lane of the entry `public_id`; `None` for `session` matches any session.
    fn entry_lane(
        &self,
        public_id: &str,
        session: Option<Option<crate::keyed_hash::Digest>>,
    ) -> Option<LaneKey> {
        self.entries.lock().ok()?.entry_lane(public_id, session)
    }

    /// WS8a: load only on an actual reference, and scan each lane once.
    /// The files of a resolved item keep their scope.
    async fn resolve_item_references(
        &self,
        items: &mut [Value],
        session: Option<crate::keyed_hash::Digest>,
        file_scopes: &mut HashMap<String, FileScope>,
    ) -> Result<(), WsError> {
        let mut refs = HashMap::<String, Vec<usize>>::new();
        for (i, item) in items.iter().enumerate() {
            if item.get("type").and_then(Value::as_str) == Some("item_reference")
                && let Some(id) = item.get("id").and_then(Value::as_str)
            {
                refs.entry(id.to_owned()).or_default().push(i);
            }
        }
        if refs.is_empty() {
            return Ok(());
        }
        let mut ordered: Vec<Arc<CacheEntry>> = {
            let entries = self.entries.lock().map_err(|_| WsError::history_limit())?;
            entries
                .by_id
                .values()
                .flatten()
                .filter(|r| r.entry.session == session)
                .map(|r| r.entry.clone())
                .collect()
        };
        if let Ok(order) = self.lane_order.lock() {
            ordered.sort_by_key(|e| {
                (
                    e.lane.is_some(),
                    order.get(&e.lane).copied().unwrap_or(usize::MAX),
                )
            });
        }
        let mut expanded = 0usize;
        for entry in ordered {
            for candidate in entry.history.expanded().await? {
                let Some(indices) = candidate
                    .get("id")
                    .and_then(Value::as_str)
                    .and_then(|id| refs.remove(id))
                else {
                    continue;
                };
                let mut files = Vec::new();
                collect_file_ids(&candidate, &mut files);
                for id in files {
                    if let Some(scope) = entry.history.file_scopes.get(&id) {
                        bind_file(file_scopes, id, scope)?;
                    }
                }
                // A hosted image edit names the provider's generated image. Replaying
                // its base64 output instead changes the request and duplicates the image.
                if candidate.get("type").and_then(Value::as_str) != Some("image_generation_call") {
                    expanded = expanded
                        .saturating_add(serialized_len(&candidate).saturating_mul(indices.len()));
                    if expanded > ResponsesWebsocketLimits::current().history_max_bytes {
                        return Err(WsError::history_limit());
                    }
                    let mut indices = indices.into_iter();
                    if let Some(first) = indices.next() {
                        for index in indices {
                            items[index] = candidate.clone();
                        }
                        items[first] = candidate;
                    }
                }
                if refs.is_empty() {
                    return Ok(());
                }
            }
        }
        Ok(())
    }
}

pub async fn responses_websocket(
    State(state): State<Gateway>,
    mut parts: axum::http::request::Parts,
) -> AppResult<Response> {
    use axum::extract::FromRequestParts;
    use axum::http::{Version, header};
    use tokio_tungstenite::tungstenite::handshake::derive_accept_key;

    // Use Axum's protocol validation, but take ownership of the upgraded IO
    // before the codec is constructed so we can reclaim peak frame capacity.
    let upgrade = parts.extensions.get::<hyper::upgrade::OnUpgrade>().cloned();
    let force_close = parts.extensions.remove::<watch::Receiver<()>>();
    if let Err(rejection) = WebSocketUpgrade::from_request_parts(&mut parts, &state).await {
        return Ok(rejection.into_response());
    }
    let Some(socket_charge) = crate::resources::memory::admit_socket() else {
        return Ok((
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::RETRY_AFTER, "1")],
            "node is under memory pressure",
        )
            .into_response());
    };
    let upgrade = upgrade.expect("validated upgrade");
    let headers = parts.headers;
    let auth = auth_tenant(&headers, &state).await?;
    // Keep only the wire options across turns, not a stale routing snapshot.
    let state = state.with_client_wire(ProviderType::Responses, &parts.uri, &headers);
    let principal = crate::upstream_websocket::principal(&auth);
    let responses_ws_mode = auth.responses_ws_mode;
    let mut response = Response::new(axum::body::Body::empty());
    if parts.version <= Version::HTTP_11 {
        use base64::Engine;
        let key = headers[header::SEC_WEBSOCKET_KEY].as_bytes();
        if !matches!(base64::engine::general_purpose::STANDARD.decode(key), Ok(bytes) if bytes.len() == 16)
        {
            return Ok(StatusCode::BAD_REQUEST.into_response());
        }
        *response.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
        let h = response.headers_mut();
        h.insert(
            header::CONNECTION,
            axum::http::HeaderValue::from_static("upgrade"),
        );
        h.insert(
            header::UPGRADE,
            axum::http::HeaderValue::from_static("websocket"),
        );
        h.insert(
            header::SEC_WEBSOCKET_ACCEPT,
            derive_accept_key(key).parse().unwrap(),
        );
    }
    let limits = ResponsesWebsocketLimits::current();
    tokio::spawn(async move {
        let _charge = socket_charge;
        if let Ok(io) = upgrade.await {
            let socket = Box::pin(WireSocket::server(io)).await;
            let identity = ConnectionIdentity {
                principal,
                responses_ws_mode,
            };
            serve_responses_websocket(socket, state, headers, limits, identity, force_close).await;
        }
    });
    Ok(response)
}
