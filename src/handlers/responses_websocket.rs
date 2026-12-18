mod connection;
use connection::*;
mod transcript;
use transcript::*;
mod entry_cache;
use entry_cache::*;
mod lane;
use lane::*;
mod turn;
use turn::*;
mod bridge;
use bridge::*;
mod controls;
use controls::*;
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
use crate::upstream_websocket::WireSocket;
use crate::upstream_websocket::{
    ResponsesWsControl, ResponsesWsLane, ResponsesWsRelay, ResponsesWsTurn, ResponsesWsTurnState,
    UPSTREAM_KIND_WEBSOCKET,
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

/// WS4a: official per-connection concurrency and named-lane bounds.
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
        #[allow(deprecated, reason = "Keep compatibility with Rust 1.88")]
        self.queued
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |q| {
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
    state: AppState,
    headers: HeaderMap,
    connection_request_id: String,
    outbound: mpsc::Sender<(Message, u32)>,
    outbound_budget: Arc<OutboundBudget>,
    principal: [u8; 32],
    connection_id: [u8; 16],
    v1: AtomicBool,
    closed: AtomicBool,
    draining: AtomicBool,
    entries: StdMutex<EntryCache>,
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
}

#[derive(Debug)]
struct WsError {
    status: u16,
    error_type: String,
    code: String,
    message: String,
    param: Option<String>,
}

impl WsError {
    fn new(status: u16, code: &str, message: impl Into<String>, param: Option<&str>) -> Self {
        Self {
            status,
            error_type: default_error_type(status).to_string(),
            code: code.to_string(),
            message: message.into(),
            param: param.map(str::to_string),
        }
    }

    fn invalid(message: impl Into<String>) -> Self {
        Self::new(400, "invalid_websocket_event", message, None)
    }

    fn invalid_request(message: &str, param: &str) -> Self {
        Self::new(400, "invalid_request", message, Some(param))
    }

    fn previous_response_not_found(id: &str) -> Self {
        Self::new(
            400,
            "previous_response_not_found",
            format!("Previous response with id '{id}' not found."),
            Some("previous_response_id"),
        )
    }

    fn connection_limit(quota: &str) -> Self {
        Self::new(
            400,
            "websocket_connection_limit_reached",
            format!(
                "Responses websocket connection limit reached ({quota}). Create a new websocket connection to continue."
            ),
            None,
        )
    }

    fn history_limit() -> Self {
        Self::new(
            400,
            "websocket_history_limit_exceeded",
            "WebSocket continuation history limit exceeded",
            Some("input"),
        )
    }

    fn parser_limit() -> Self {
        Self::new(
            502,
            "websocket_sse_limit_exceeded",
            "upstream SSE frame exceeded the WebSocket bridge limit",
            None,
        )
    }

    fn from_app(err: &AppError) -> Self {
        let status = err.upstream_status.unwrap_or(err.status.as_u16());
        Self {
            status,
            error_type: err
                .upstream_type
                .clone()
                .unwrap_or_else(|| err.error_type.clone()),
            code: err
                .upstream_code
                .clone()
                .unwrap_or_else(|| err.code.clone()),
            message: err.message.clone(),
            param: err.upstream_param.clone().or_else(|| err.param.clone()),
        }
    }

    /// WS12c: a native `{"error":{...}}` body or an SSE `error` event (flat or nested).
    fn from_error_value(value: &Value, http_status: Option<u16>) -> Self {
        let error = value
            .get("error")
            .filter(|error| error.is_object())
            .unwrap_or(value);
        let text = |key: &str| error.get(key).and_then(Value::as_str).map(str::to_string);
        let error_type = text("type").filter(|kind| kind != "error");
        let status = http_status
            .or_else(|| {
                value
                    .get("status")
                    .and_then(Value::as_u64)
                    .map(|s| s as u16)
            })
            .or_else(|| {
                error
                    .get("status")
                    .and_then(Value::as_u64)
                    .map(|s| s as u16)
            })
            .unwrap_or_else(|| status_for_error_type(error_type.as_deref()));
        Self {
            status,
            error_type: error_type.unwrap_or_else(|| default_error_type(status).to_string()),
            code: text("code").unwrap_or_else(|| default_error_type(status).to_string()),
            message: text("message").unwrap_or_else(|| "upstream error".to_string()),
            param: text("param"),
        }
    }

    fn frame(&self) -> Value {
        json!({
            "type": "error",
            "status": self.status,
            "error": {
                "type": self.error_type,
                "code": self.code,
                "message": self.message,
                "param": self.param,
            }
        })
    }
}

fn default_error_type(status: u16) -> &'static str {
    if (400..500).contains(&status) {
        "invalid_request_error"
    } else {
        "server_error"
    }
}

fn status_for_error_type(error_type: Option<&str>) -> u16 {
    match error_type {
        Some("invalid_request_error") => 400,
        Some("authentication_error") => 401,
        Some("permission_error") => 403,
        Some("not_found_error") => 404,
        Some("rate_limit_error") => 429,
        _ => 500,
    }
}

impl Connection {
    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    fn is_draining(&self) -> bool {
        self.draining.load(Ordering::Acquire)
    }

    fn start_drain(&self) {
        if !self.draining.swap(true, Ordering::AcqRel) {
            self.drain_notify.notify_waiters();
        }
    }

    fn mark_closed(&self) {
        self.closed.store(true, Ordering::Release);
        self.lifetime.send_replace(true);
    }

    fn is_v1(&self) -> bool {
        self.v1.load(Ordering::Acquire)
    }

    async fn send_text(&self, text: String) -> bool {
        let charge = self.outbound_budget.charge_for(text.len());
        let item = (Message::Text(text.into()), charge);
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
        session: Option<[u8; 32]>,
    ) -> Result<Option<Arc<CacheEntry>>, WsError> {
        let mut entries = self.entries.lock().map_err(|_| WsError::history_limit())?;
        Ok(entries.get_for_session(public_id, session))
    }

    fn get_appendable_entry(&self, lane: &LaneKey) -> Result<Option<Arc<CacheEntry>>, WsError> {
        let mut entries = self.entries.lock().map_err(|_| WsError::history_limit())?;
        Ok(entries.get_appendable(lane))
    }

    fn update_entry_history(&self, public_id: &str, history: Transcript) {
        let protected = self.active_parent_ids();
        let mut retired = Vec::new();
        let unused = {
            let Ok(mut entries) = self.entries.lock() else {
                return;
            };
            entries.update_history(public_id, history, &protected, &mut retired)
        };
        // Last reference may close a spool file. Never do that under the cache lock.
        drop(unused);
        drop(retired);
    }

    fn remove_entry(&self, lane: &LaneKey, public_id: &str) {
        let retired = self
            .entries
            .lock()
            .ok()
            .and_then(|mut entries| entries.remove_by_id(lane, public_id, None));
        drop(retired);
    }

    fn remove_entry_for_session(&self, lane: &LaneKey, public_id: &str, session: Option<[u8; 32]>) {
        let retired = self
            .entries
            .lock()
            .ok()
            .and_then(|mut entries| entries.remove_by_id(lane, public_id, Some(session)));
        drop(retired);
    }

    fn entry_lane(&self, public_id: &str) -> Option<LaneKey> {
        let entries = self.entries.lock().ok()?;
        entries
            .by_id
            .get(public_id)
            .map(|record| record.entry.lane.clone())
    }

    /// WS8a: load only on an actual reference, and scan each lane once.
    /// Carries verified media resource bindings from resolved items (P1 #3).
    async fn resolve_item_references(
        &self,
        items: &mut [Value],
        session: Option<[u8; 32]>,
        bindings: &mut HashMap<String, urp::MediaResource>,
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
                merge_entry_resource_bindings(
                    &candidate,
                    &entry.history.resource_bindings,
                    bindings,
                )?;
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

fn merge_entry_resource_bindings(
    candidate: &Value,
    entry_bindings: &HashMap<String, urp::MediaResource>,
    bindings: &mut HashMap<String, urp::MediaResource>,
) -> Result<(), WsError> {
    if entry_bindings.is_empty() {
        return Ok(());
    }
    let mut keys = Vec::new();
    collect_media_resource_keys(candidate, &mut keys);
    for key in keys {
        if let Some(scope) = entry_bindings.get(&key) {
            merge_resource_binding(bindings, key, scope)?;
        }
    }
    Ok(())
}

pub async fn responses_websocket(
    State(state): State<AppState>,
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
    let upgrade = upgrade.expect("validated upgrade");
    let headers = parts.headers;
    let auth = auth_tenant(&headers, &state).await?;
    // Keep only the wire options across turns, not a stale routing snapshot.
    let state = state.with_client_wire(ProviderType::Responses, &parts.uri, &headers);
    let principal = crate::upstream_websocket::principal(&auth);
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
        if let Ok(io) = upgrade.await {
            let socket = Box::pin(WireSocket::server(io)).await;
            serve_responses_websocket(socket, state, headers, limits, principal, force_close).await;
        }
    });
    Ok(response)
}
