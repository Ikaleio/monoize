use super::*;
use crate::capture::{AttemptRecorder, CallSlot};
use crate::urp::FileScope;
use std::sync::Weak;

pub(super) const TURN_STATE_HEADER: &str = "x-codex-turn-state";
pub(crate) const UPSTREAM_KIND_WEBSOCKET: u8 = 1;
pub(crate) const UPSTREAM_KIND_HTTP: u8 = 2;

/// WS2h: one lane's pinned upstream session and its continuation basis.
#[derive(Default)]
pub(crate) struct ResponsesWsSlot {
    pub(super) session: Option<Box<dyn ResponsesWsSession>>,
    pub(super) lease: Option<pool::Lease>,
    pub(super) route: Option<history::Digest>,
    pub(super) static_route: Option<history::Digest>,
    pub(super) has_dynamic_affinity: bool,
    pub(super) policy: history::Digest,
    pub(super) generation: u64,
    pub(super) updates: Option<watch::Receiver<u64>>,
    pub(super) reconcile_updates: Option<watch::Receiver<u64>>,
    pub(super) pool: Option<Weak<WsPool>>,
    pub(super) identity: Option<history::Digest>,
    pub(super) hint: Option<history::Digest>,
    pub(super) checkpoint: Option<history::Basis>,
    pub(super) channel_id: String,
    pub(super) last_upstream_id: Option<String>,
    pub(super) last_public_id: Option<String>,
    pub(super) last_tip: Option<history::Tip>,
    /// Number of input items of steers the upstream left pending after `last_output`;
    /// the upstream prepends them itself on an incremental create.
    pub(super) pending_steer_parts: usize,
    pub(super) turn_state: Option<String>,
    pub(super) stashed: Vec<String>,
    /// Upstream response id -> public response id for every response read on
    /// this lane, so relayed acknowledgements can be rewritten (WS19).
    pub(super) public_ids: HashMap<String, String>,
    /// Recent `store: true` responses of this lane. The upstream keeps them,
    /// so a turn may continue any of them, not only the latest.
    pub(super) stored: VecDeque<Arc<pool::Anchor>>,
    /// Set while `session` is a named stream of the connection's dedicated socket.
    pub(super) preserve: Option<preserve::Binding>,
    /// Connection-level close signal for this lane's dedicated socket between turns.
    pub(super) close_sink: Option<Weak<PreserveConnection>>,
}

impl ResponsesWsSlot {
    pub(super) fn bind_scope(&mut self, scope: pool::Scope) {
        self.route = Some(scope.route);
        self.static_route = Some(scope.static_route);
        self.has_dynamic_affinity = scope.has_dynamic_affinity;
        self.policy = scope.policy;
        self.identity = scope.identity;
        self.hint = scope.hint;
    }

    pub(super) fn clear_continuation_state(&mut self) {
        self.checkpoint = None;
        self.last_upstream_id = None;
        self.last_public_id = None;
        self.last_tip = None;
        self.public_ids.clear();
        self.stored.clear();
        self.turn_state = None;
        self.pending_steer_parts = 0;
        self.stashed.clear();
    }

    pub(super) fn forget_session_state(&mut self) {
        self.session = None;
        self.lease = None;
        self.preserve = None;
        self.clear_continuation_state();
        self.public_ids = HashMap::new();
    }

    pub(super) fn release(&mut self) {
        if self.stashed.is_empty()
            && self.pending_steer_parts == 0
            && self
                .lease
                .as_ref()
                .is_some_and(|lease| lease.reusable && lease.hub.is_none())
            && let Some(mut lease) = self.lease.take()
            && let Some(session) = self.session.take()
        {
            // A transport token belongs only to a verified continuation on
            // this exact lane. It must never move to a spare or a fork.
            if self.turn_state.is_some() {
                if lease.anchor.is_none() {
                    return;
                }
                if lease.scope.identity.is_some() {
                    lease.turn_state = self.turn_state.take();
                }
            }
            lease.park(session);
        }
    }
}

/// WS4b: one event the handler must order into a response's egress stream.
pub(crate) struct ResponsesWsRelay {
    pub(crate) value: Value,
    _credit: ByteCharge,
    /// Read after the upstream terminal of its response, so it must not reach
    /// the client before that terminal does.
    pub(crate) post_terminal: bool,
    /// An upstream binary message to relay verbatim; `value` is null.
    pub(crate) binary: Option<bytes::Bytes>,
}

/// WS2i: a stashed automatic successor waiting for its WS18 turn.
pub(crate) struct ResponsesWsSuccessor {
    pub(crate) steer_inputs: Vec<Value>,
    pub(crate) channel_id: String,
    pub(crate) upstream_model: String,
}

pub(crate) struct ResponsesWsLane {
    slot: Arc<AsyncMutex<ResponsesWsSlot>>,
    pub(super) relay: mpsc::UnboundedSender<ResponsesWsRelay>,
    pub(super) successor: std::sync::Mutex<Option<ResponsesWsSuccessor>>,
    wake: tokio::sync::Notify,
}

impl ResponsesWsLane {
    /// `relay` receives acknowledgement events that bypass the stream decoder.
    pub(crate) fn new(relay: mpsc::UnboundedSender<ResponsesWsRelay>) -> Self {
        Self {
            slot: Arc::new(AsyncMutex::new(ResponsesWsSlot::default())),
            relay,
            successor: std::sync::Mutex::new(None),
            wake: tokio::sync::Notify::new(),
        }
    }

    pub(super) fn relay_event(&self, value: Value, post_terminal: bool) -> bool {
        let Some(credit) = queue_credit(resident_value(&value) + 128) else {
            return false;
        };
        self.relay
            .send(ResponsesWsRelay {
                value,
                post_terminal,
                _credit: credit,
                binary: None,
            })
            .is_ok()
    }

    pub(super) fn relay_binary(&self, data: bytes::Bytes) -> bool {
        let Some(credit) = queue_credit(data.len() + 128) else {
            return false;
        };
        self.relay
            .send(ResponsesWsRelay {
                value: Value::Null,
                post_terminal: false,
                _credit: credit,
                binary: Some(data),
            })
            .is_ok()
    }

    pub(crate) fn take_successor(&self) -> Option<ResponsesWsSuccessor> {
        self.successor.lock().ok()?.take()
    }

    pub(crate) fn has_successor(&self) -> bool {
        self.successor
            .lock()
            .is_ok_and(|successor| successor.is_some())
    }

    pub(super) async fn lock_slot(&self) -> OwnedMutexGuard<ResponsesWsSlot> {
        // A feeder may hand the locked slot directly to the watcher after a
        // waiter arrived. Always leave a wake permit before blocking for it.
        if let Ok(slot) = self.slot.clone().try_lock_owned() {
            return slot;
        }
        self.wake.notify_one();
        self.slot.clone().lock_owned().await
    }

    /// WS17: releases the encoded history of an evicted entry. Late notifications
    /// stay attributable, and a queued pending steer still forces a fresh session.
    pub(crate) async fn forget_continuation(self: &Arc<Self>) {
        let mut slot = self.lock_slot().await;
        let evicted_public = slot.last_public_id.take();
        if let Some(public) = evicted_public.as_deref() {
            slot.stored.retain(|anchor| anchor.public != public);
        }
        if let (Some(binding), Some(public)) = (&slot.preserve, evicted_public.as_deref()) {
            binding.unpublish(public);
        }
        slot.last_upstream_id = None;
        slot.checkpoint = None;
        slot.turn_state = None;
        if let Some(lease) = &mut slot.lease {
            if let (Some(public), Some(identity)) =
                (evicted_public.as_deref(), lease.scope.identity)
            {
                lease.unpublish(identity, public);
            }
            lease.anchor = None;
        }
        slot.last_tip = None;
        if slot.session.is_some() && slot.stashed.is_empty() {
            tokio::spawn(watch_idle_session(slot, self.clone()));
        }
    }

    pub(crate) async fn close(&self) {
        let mut slot = self.lock_slot().await;
        slot.release();
        if let Some(mut session) = slot.session.take() {
            session.close().await;
        }
        slot.forget_session_state();
    }
}

/// WS2h item 6: reads a pinned session between turns so late notifications
/// reach the client attributed to their own response.
pub(super) async fn watch_idle_session(
    mut slot: OwnedMutexGuard<ResponsesWsSlot>,
    lane: Arc<ResponsesWsLane>,
) {
    let settings = crate::runtime_settings::current();
    let idle_end = tokio::time::Instant::now()
        + Duration::from_secs(settings.responses_pool_session_ttl_secs as u64);
    let deadline = slot.lease.as_ref().map_or(idle_end, |lease| {
        idle_end.min(lease.born + Duration::from_secs(settings.responses_pool_max_age_secs as u64))
    });
    let mut updates = slot.updates.clone();
    let mut reconcile_updates = slot.reconcile_updates.clone();
    let pool = slot.pool.clone();
    let route = slot.route;
    let static_route = slot.static_route;
    let has_dynamic_affinity = slot.has_dynamic_affinity;
    if updates
        .as_ref()
        .is_some_and(|rx| *rx.borrow() != slot.generation)
    {
        slot.forget_session_state();
        return;
    }
    while let Some(session) = slot.session.as_mut() {
        tokio::select! {
            biased;
            _ = async { if let Some(rx) = &mut updates { let _ = rx.changed().await; } }, if updates.is_some() => {
                slot.forget_session_state();
                break;
            }
            _ = async { if let Some(rx) = &mut reconcile_updates { let _ = rx.changed().await; } }, if reconcile_updates.is_some() => {
                let retired = match (pool.as_ref().and_then(Weak::upgrade), route, static_route) {
                    (Some(pool), Some(r), Some(sr)) => !pool.is_route_active(r, sr, has_dynamic_affinity),
                    _ => false,
                };
                if retired {
                    if let Some(mut held) = slot.session.take() { held.close().await; }
                    slot.forget_session_state();
                    break;
                }
            }
            _ = tokio::time::sleep_until(deadline) => {
                if let Some(mut held) = slot.session.take() { held.close().await; }
                slot.forget_session_state();
                break;
            }
            _ = lane.wake.notified() => break,
            _ = lane.relay.closed() => { slot.forget_session_state(); break; }
            next = session.next_text() => {
                let keep = match next {
                    Ok(Some(text)) => relay_idle_frame(&mut slot, &lane, &text),
                    Ok(None) | Err(_) => false,
                };
                if !keep {
                    if let Some(mut session) = slot.session.take() {
                        publish_idle_close(&slot, session.as_mut());
                        session.close().await;
                    }
                    slot.forget_session_state();
                    break;
                }
            }
        }
    }
}

/// An upstream close of an idle dedicated socket ends the downstream connection.
fn publish_idle_close(slot: &ResponsesWsSlot, session: &mut dyn ResponsesWsSession) {
    if let Some(frame) = session.take_close_frame()
        && let Some(sink) = slot.close_sink.as_ref().and_then(Weak::upgrade)
    {
        sink.publish_close(frame);
    }
}

/// Returns false when the frame shows the session is no longer idle-consistent.
fn relay_idle_frame(slot: &mut ResponsesWsSlot, lane: &ResponsesWsLane, text: &str) -> bool {
    let Ok(mut value) = serde_json::from_str::<Value>(text) else {
        return false;
    };
    let kind = value
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let ack = kind.starts_with("response.interrupt.") || kind.starts_with("response.steer.");
    // An `error` between turns is a connection-level notice, such as the
    // connection lifetime limit. Relay it and keep reading for the close.
    if !ack && kind.starts_with("response.") {
        return false;
    }
    capture_turn_state(slot, &value);
    map_known_response_ids(&mut value, &slot.public_ids);
    lane.relay_event(value, true)
}

pub(super) fn capture_turn_state(slot: &mut ResponsesWsSlot, value: &Value) {
    if value.get("type").and_then(Value::as_str) == Some("codex.response.metadata")
        && let Some(turn_state) = value
            .get("headers")
            .and_then(|headers| headers.get(TURN_STATE_HEADER))
            .and_then(Value::as_str)
        && turn_state.len() <= 8192
    {
        slot.turn_state = Some(turn_state.to_string());
    }
}

/// WS19: rewrites `response_id` and `previous_response_id` members naming a
/// known upstream response to that response's public id.
pub(super) fn map_known_response_ids(value: &mut Value, public_ids: &HashMap<String, String>) {
    match value {
        Value::Object(object) => {
            for (key, child) in object.iter_mut() {
                if matches!(key.as_str(), "response_id" | "previous_response_id")
                    && let Some(public) = child.as_str().and_then(|id| public_ids.get(id))
                {
                    // Real upstream ids map to themselves; only aliases are rewritten.
                    if child.as_str() != Some(public.as_str()) {
                        *child = Value::String(public.clone());
                    }
                } else {
                    map_known_response_ids(child, public_ids);
                }
            }
        }
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| map_known_response_ids(item, public_ids)),
        _ => {}
    }
}

/// The first `response_id` member at any depth (e.g. `timing_metrics.response_id`).
pub(crate) fn find_response_id(value: &Value) -> Option<&str> {
    match value {
        Value::Object(object) => object
            .get("response_id")
            .and_then(Value::as_str)
            .or_else(|| object.values().find_map(find_response_id)),
        Value::Array(items) => items.iter().find_map(find_response_id),
        _ => None,
    }
}

#[derive(Default)]
pub(crate) struct ResponsesWsTurnState {
    pub(crate) timing: Option<timing::TurnTiming>,
    upstream_kind: AtomicU8,
    local_warmup: AtomicBool,
    pub(super) create_rejected: AtomicBool,
    pub(crate) interrupt_fallback: tokio::sync::Notify,
    pub(super) steer_rejected: AtomicBool,
    pub(super) feeders: std::sync::atomic::AtomicUsize,
    feeder_done: tokio::sync::Notify,
    /// Inputs of accepted steers answered with `response.steer.pending`.
    pub(super) pending_steers: std::sync::Mutex<Vec<Value>>,
    /// The calls without a result that the encoder left out of this request.
    unanswered_calls: std::sync::Mutex<Option<history::Digest>>,
    /// Where the channel that answered stores its files.
    file_scope: std::sync::Mutex<Option<FileScope>>,
    /// How this turn's dedicated upstream socket ended before its terminal.
    upstream_close: std::sync::Mutex<Option<UpstreamCloseFrame>>,
    /// The client-visible response id: the upstream id unless an alias was set.
    public_id: std::sync::Mutex<Option<String>>,
    /// How the create of this turn sent its input.
    dispatch: std::sync::Mutex<Option<UpstreamDispatch>>,
    tap: std::sync::Mutex<Option<AttemptRecorder>>,
    recorded_call: std::sync::OnceLock<CallSlot>,
}

impl ResponsesWsTurnState {
    pub(crate) fn for_downstream(headers: &axum::http::HeaderMap) -> Self {
        Self {
            timing: timing::TurnTiming::requested(headers),
            ..Self::default()
        }
    }

    pub(crate) fn record_for(&self, tap: AttemptRecorder) {
        self.recorded_call.get_or_init(CallSlot::default);
        *self.tap.lock().unwrap() = Some(tap);
    }

    pub(crate) fn stop_recording(&self) {
        if let Some(slot) = self.recorded_call.get() {
            *self.tap.lock().unwrap() = None;
            slot.set(None);
        }
    }

    pub(super) fn capture_enabled(&self) -> bool {
        self.recorded_call.get().is_some() && self.tap.lock().unwrap().is_some()
    }

    /// Records a create that went out. The turn can need another one, in full, when the upstream
    /// lost the earlier turn.
    pub(super) fn capture_frame(&self, text: String) {
        if let Some(tap) = &*self.tap.lock().unwrap() {
            let call = tap.call_text("websocket", text.into());
            self.recorded_call.get().unwrap().set(Some(call));
        }
    }

    pub(crate) fn recorded_call(&self) -> Option<CallSlot> {
        self.recorded_call.get().cloned()
    }

    pub(crate) fn take_upstream_close(&self) -> Option<UpstreamCloseFrame> {
        self.upstream_close.lock().ok()?.take()
    }

    pub(crate) fn set_upstream_close(&self, frame: UpstreamCloseFrame) {
        if let Ok(mut guard) = self.upstream_close.lock() {
            *guard = Some(frame);
        }
    }

    pub(crate) fn set_public_response_id(&self, id: String) {
        if let Ok(mut guard) = self.public_id.lock() {
            *guard = Some(id);
        }
    }

    pub(crate) fn public_response_id(&self) -> Option<String> {
        self.public_id.lock().ok()?.clone()
    }

    pub(crate) fn dispatch(&self) -> Option<UpstreamDispatch> {
        *self.dispatch.lock().ok()?
    }

    pub(super) fn set_dispatch(&self, dispatch: UpstreamDispatch) {
        if let Ok(mut guard) = self.dispatch.lock() {
            *guard = Some(dispatch);
        }
    }

    pub(super) fn mark_replayed(&self) {
        if let Ok(mut guard) = self.dispatch.lock() {
            *guard = guard.map(UpstreamDispatch::replayed);
        }
    }

    /// A rejection permits routing only for the attempt that received it.
    pub(crate) fn take_create_rejection(&self) -> bool {
        self.create_rejected.swap(false, Ordering::AcqRel)
    }

    pub(crate) fn take_pending_steers(&self) -> Vec<Value> {
        self.pending_steers
            .lock()
            .map(|mut pending| std::mem::take(&mut *pending))
            .unwrap_or_default()
    }

    pub(crate) fn set_unanswered_calls(&self, calls: Option<history::Digest>) {
        if let Ok(mut guard) = self.unanswered_calls.lock() {
            *guard = calls;
        }
    }

    pub(super) fn unanswered_calls(&self) -> Option<history::Digest> {
        self.unanswered_calls.lock().ok().and_then(|g| *g)
    }

    pub(crate) fn set_file_scope(&self, scope: FileScope) {
        if let Ok(mut guard) = self.file_scope.lock() {
            *guard = Some(scope);
        }
    }

    pub(crate) fn file_scope(&self) -> Option<FileScope> {
        self.file_scope.lock().ok().and_then(|g| g.clone())
    }
}

/// WS2i: Channels whose upstream WebSocket rejected `response.steer`.
pub(super) static STEERING_REJECTING_CHANNELS: std::sync::LazyLock<
    std::sync::Mutex<HashSet<history::Digest>>,
> = std::sync::LazyLock::new(Default::default);

pub(super) fn channel_rejects_steering(route: &history::Digest) -> bool {
    STEERING_REJECTING_CHANNELS
        .lock()
        .is_ok_and(|channels| channels.contains(route))
}

impl ResponsesWsTurnState {
    /// WS2i: waits until every upstream feeder of this turn finished reading,
    /// including steering follow-ups after the terminal.
    pub(crate) async fn wait_feeders(&self) {
        loop {
            let notified = self.feeder_done.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.feeders.load(Ordering::Acquire) == 0 {
                return;
            }
            notified.await;
        }
    }

    pub(super) fn feeder_finished(&self) {
        self.feeders.fetch_sub(1, Ordering::AcqRel);
        self.feeder_done.notify_waiters();
    }
    /// WS12b: steering must fail locally for this turn's upstream.
    pub(crate) fn steer_rejected(&self) -> bool {
        self.steer_rejected.load(Ordering::Acquire)
    }

    pub(crate) fn upstream_kind(&self) -> u8 {
        self.upstream_kind.load(Ordering::Acquire)
    }

    pub(crate) fn set_upstream_kind(&self, kind: u8) {
        self.upstream_kind.store(kind, Ordering::Release);
    }

    pub(crate) fn local_warmup(&self) -> bool {
        self.local_warmup.load(Ordering::Acquire)
    }

    pub(crate) fn set_local_warmup(&self) {
        self.local_warmup.store(true, Ordering::Release);
    }
}

/// WS2a: per-turn context the WebSocket handler passes to the Responses pipeline.
#[derive(Clone)]
pub(crate) struct ResponsesWsTurn {
    pub(crate) detached: bool,
    pub(crate) principal: crate::keyed_hash::Digest,
    pub(crate) connection_id: [u8; 16],
    pub(crate) body_session: Option<crate::keyed_hash::Digest>,
    pub(crate) control: watch::Receiver<ResponsesWsControl>,
    pub(crate) steer: Arc<std::sync::Mutex<Option<mpsc::Receiver<Value>>>>,
    pub(crate) lane: Arc<ResponsesWsLane>,
    pub(crate) state: Arc<ResponsesWsTurnState>,
    pub(crate) public_response_id: String,
    pub(crate) previous_response_id: Option<String>,
    /// The upstream response the reconstructed input continues when this
    /// connection does not hold its history. Only an upstream WebSocket can
    /// carry it; the turn sends it verbatim whenever it sends no delta.
    pub(crate) external_parent: Option<String>,
    /// Where the files in the reconstructed input are stored, by their id or private address.
    pub(crate) file_scopes: HashMap<String, FileScope>,
    pub(crate) warmup: bool,
    /// WS18: Channel id and upstream model of the session the successor reads.
    pub(crate) successor: Option<(String, String)>,
    pub(crate) client_metadata: Option<Value>,
    /// WS5a: Monoize appended `reasoning.encrypted_content` to `include`.
    pub(crate) encrypted_include_added: bool,
    /// True once the downstream connection closed; outlives the turn's own
    /// control so post-terminal reading still observes disconnects (WS2g).
    pub(crate) connection_closed: watch::Receiver<bool>,
    /// The API key requires verbatim named streams on a dedicated socket.
    pub(crate) force_named: bool,
    /// The client's `stream_id` of this lane; `None` is the default lane.
    pub(crate) downstream_stream_id: Option<String>,
    /// Owner of the downstream connection's dedicated named-stream sockets.
    pub(crate) preserve_connection: Option<Arc<PreserveConnection>>,
    /// The client create carried `generate: true`.
    pub(crate) explicit_generate: bool,
    /// The client create carried `stream: false` (Standard dialect only).
    pub(crate) explicit_stream_false: bool,
    /// The client create carried `background: true` (Standard dialect only).
    pub(crate) explicit_background: bool,
}

impl ResponsesWsTurn {
    /// `gone` turns true when the client leaves, which interrupts the answer.
    pub(crate) fn for_http(public_response_id: String, gone: watch::Receiver<bool>) -> Self {
        let (relay, _) = mpsc::unbounded_channel();
        Self {
            detached: true,
            principal: Default::default(),
            connection_id: [0; 16],
            body_session: None,
            lane: Arc::new(ResponsesWsLane::new(relay)),
            state: Arc::default(),
            steer: Arc::default(),
            control: watch::channel(ResponsesWsControl::Running).1,
            connection_closed: gone,
            public_response_id,
            previous_response_id: None,
            external_parent: None,
            file_scopes: HashMap::new(),
            warmup: false,
            successor: None,
            client_metadata: None,
            encrypted_include_added: false,
            force_named: false,
            downstream_stream_id: None,
            preserve_connection: None,
            explicit_generate: false,
            explicit_stream_false: false,
            explicit_background: false,
        }
    }

    /// The client-visible response id; the internal handle until upstream named one.
    pub(crate) fn public_id(&self) -> String {
        self.state
            .public_response_id()
            .unwrap_or_else(|| self.public_response_id.clone())
    }

    pub(crate) fn is_disconnected(&self) -> bool {
        *self.control.borrow() == ResponsesWsControl::Disconnected
            || *self.connection_closed.borrow()
    }
}
