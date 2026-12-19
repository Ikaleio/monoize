use super::*;
use std::task::Poll;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

struct LaneHandle {
    jobs: mpsc::Sender<LaneJob>,
    worker: tokio::task::JoinHandle<()>,
}

pub(super) struct ReadyBody {
    pub(super) event: Map<String, Value>,
    pub(super) payload: Option<Arc<crate::payload::Payload>>,
    pub(super) _credit: crate::upstream_websocket::ByteCharge,
}

pub(super) enum QueuedBody {
    Ready(Box<ReadyBody>),
    Stored(Snapshot, Option<Arc<crate::payload::Payload>>),
}

pub(super) struct LaneJob {
    pub(super) append: bool,
    pub(super) body: QueuedBody,
}

/// The authenticated identity a connection keeps for all of its turns.
pub(super) struct ConnectionIdentity {
    pub(super) principal: [u8; 32],
    pub(super) responses_ws_mode: ResponsesWsMode,
}

type Outbound = (Message, u32);

const MAX_WRITE_BATCH_FRAMES: usize = 16;
const MAX_WRITE_BATCH_BYTES: usize = 16 * 1024;
const PING_INTERVAL: Duration = Duration::from_secs(20);

fn drain_outbound(rx: &mut mpsc::Receiver<Outbound>, budget: &OutboundBudget) {
    rx.close();
    while let Ok((_, c)) = rx.try_recv() {
        budget.release(c);
    }
}

// One owner of both halves: a codec reset cannot race a partial send. Keep
// serving the writer when the reader is waiting to enqueue an error response.
async fn pump(
    mut socket: WireSocket,
    inbound: mpsc::Sender<Message>,
    mut rx: mpsc::Receiver<Outbound>,
    budget: Arc<OutboundBudget>,
) {
    let mut pending = None;
    // Track downstream writes per socket, but only rearm the timer when it wakes.
    let mut ping = std::pin::pin!(tokio::time::sleep(PING_INTERVAL));
    let mut ping_at = ping.deadline();
    // A queued close carries the upstream close the downstream must mirror.
    let mut close = None;
    loop {
        tokio::select! {
            permit = inbound.reserve(), if pending.is_some() => {
                match permit {
                    Ok(p) => { p.send(pending.take().unwrap()); }
                    Err(_) => break,
                }
            }
            msg = socket.next(), if pending.is_none() => {
                match msg {
                    Some(Ok(Message::Close(_))) | None => {
                        drain_outbound(&mut rx, &budget);
                        return;
                    }
                    Some(Ok(msg)) => match inbound.try_send(msg) {
                        Ok(()) => {}
                        Err(tokio::sync::mpsc::error::TrySendError::Full(msg)) => pending = Some(msg),
                        Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => break,
                    },
                    Some(Err(err)) => {
                        tracing::debug!(error = %err, "Responses WebSocket receive failed");
                        break;
                    }
                }
            }
            () = &mut ping => {
                if tokio::time::Instant::now() >= ping_at {
                    let send = socket.send(Message::Ping(bytes::Bytes::new()));
                    if !matches!(tokio::time::timeout(WRITE_DEADLINE, send).await, Ok(Ok(()))) {
                        drain_outbound(&mut rx, &budget);
                        return;
                    }
                    ping_at = tokio::time::Instant::now() + PING_INTERVAL;
                }
                ping.as_mut().reset(ping_at);
            }
            message = rx.recv() => {
                let Some((message, charge)) = message else { break };
                budget.release(charge);
                if let Message::Close(frame) = message {
                    close = frame;
                    break;
                }
                let mut batch_bytes = message.len();
                let mut frames = 1usize;
                let mut close_after = false;
                let ok = {
                    let write_fut = async {
                        socket.feed(message).await?;
                        while frames < MAX_WRITE_BATCH_FRAMES && batch_bytes < MAX_WRITE_BATCH_BYTES {
                            match rx.try_recv() {
                                Ok((Message::Close(frame), next_charge)) => {
                                    budget.release(next_charge);
                                    close = frame;
                                    close_after = true;
                                    break;
                                }
                                Ok((next_msg, next_charge)) => {
                                    budget.release(next_charge);
                                    batch_bytes = batch_bytes.saturating_add(next_msg.len());
                                    frames += 1;
                                    socket.feed(next_msg).await?;
                                }
                                Err(_) => break,
                            }
                        }
                        socket.flush().await
                    };
                    // Fast path: 99.99% of writes fit in the kernel socket buffer and
                    // complete on the first poll without touching Tokio's timer wheel.
                    let mut fut = std::pin::pin!(write_fut);
                    match futures_util::poll!(&mut fut) {
                        Poll::Ready(res) => res.is_ok(),
                        Poll::Pending => matches!(tokio::time::timeout(WRITE_DEADLINE, fut).await, Ok(Ok(()))),
                    }
                };
                if !ok {
                    drain_outbound(&mut rx, &budget);
                    return;
                }
                if close_after {
                    break;
                }
                ping_at = tokio::time::Instant::now() + PING_INTERVAL;
            }
        }
    }
    drain_outbound(&mut rx, &budget);
    drop(inbound);
    if close
        .as_ref()
        .is_some_and(|frame| frame.code == CloseCode::Abnormal)
    {
        return;
    }
    let _ = tokio::time::timeout(WRITE_DEADLINE, socket.send(Message::Close(close))).await;
}

async fn wait_force_close(force_close: &mut Option<watch::Receiver<()>>) {
    match force_close {
        Some(rx) => {
            let _ = rx.changed().await;
        }
        None => std::future::pending().await,
    }
}

fn log_ws_layout_once() {
    static LAYOUT: std::sync::Once = std::sync::Once::new();
    LAYOUT.call_once(|| {
        tracing::debug!(
            socket_bytes = size_of::<WireSocket>(),
            connection_bytes = size_of::<Connection>(),
            reader_bytes = size_of::<ConnectionReader>(),
            lane_bytes = size_of::<ResponsesWsLane>(),
            active_turn_bytes = size_of::<ActiveTurn>(),
            prepared_turn_bytes = size_of::<PreparedTurn>(),
            turn_state_bytes = size_of::<ResponsesWsTurnState>(),
            bridge_bytes = size_of::<TurnBridge>(),
            history_entry_bytes = size_of::<CacheEntry>(),
            job_bytes = size_of::<LaneJob>(),
            egress_bytes = size_of::<Outbound>(),
            "Responses WS inline layout (excludes heap allocations)"
        )
    });
}

fn build_connection_state(
    state: AppState,
    headers: HeaderMap,
    identity: ConnectionIdentity,
    outbound: mpsc::Sender<Outbound>,
    outbound_budget: Arc<OutboundBudget>,
) -> (Arc<Connection>, ConnectionReader) {
    let beta = headers
        .get("openai-beta")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string();
    let v2_header = beta.contains("responses_websockets=2026-02-06");
    let v1_header = beta.contains("responses_websockets=2026-02-04") && !v2_header;
    let connection_request_id = extract_request_id(&headers).unwrap_or_default();
    let conn = Arc::new(Connection {
        state,
        headers,
        connection_request_id,
        outbound,
        outbound_budget,
        principal: identity.principal,
        connection_id: *uuid::Uuid::new_v4().as_bytes(),
        v1: AtomicBool::new(v1_header),
        closed: AtomicBool::new(false),
        draining: AtomicBool::new(false),
        entries: StdMutex::new(EntryCache::default()),
        publishing: StdMutex::default(),
        lane_order: StdMutex::new(HashMap::new()),
        active: StdMutex::new(HashMap::new()),
        generating: Arc::new(Semaphore::new(MAX_GENERATING_TURNS)),
        accepted_turns: std::sync::atomic::AtomicUsize::new(0),
        shutdown: tokio::sync::Notify::new(),
        drain_notify: tokio::sync::Notify::new(),
        lifetime: watch::channel(false).0,
        responses_ws_mode: identity.responses_ws_mode,
        preserve_connection: PreserveConnection::new(),
        close_frame: StdMutex::new(None),
    });
    let reader = ConnectionReader {
        conn: conn.clone(),
        v2_header,
        lanes: HashMap::new(),
        named_lanes: 0,
        inbound_bytes: 0,
        first_text: true,
    };
    (conn, reader)
}

async fn handle_drain_message(conn: &Arc<Connection>, msg: Option<Message>) -> bool {
    match msg {
        None | Some(Message::Close(_)) => false,
        Some(Message::Text(text)) => {
            if text.len() <= ResponsesWebsocketLimits::current().message_max_bytes
                && text.contains("\"response.interrupt\"")
                && let Ok(Value::Object(event)) = serde_json::from_str::<Value>(text.as_str())
                && event.get("type").and_then(Value::as_str) == Some("response.interrupt")
            {
                if let Some(error) = handle_interrupt(conn, &event).await {
                    let _ = conn.send_error(&None, error).await;
                }
                return true;
            }
            let lane = extract_stream_id_from_raw(text.as_str());
            drop(text);
            let _ = conn
                .send_error(&lane, WsError::connection_limit("connection draining"))
                .await;
            true
        }
        Some(_) => true,
    }
}

async fn drain_active_lanes(
    conn: &Arc<Connection>,
    reader: &mut ConnectionReader,
    stream: &mut mpsc::Receiver<Message>,
    shutdown_drain: bool,
    force_close: &mut Option<watch::Receiver<()>>,
) -> bool {
    let lanes = std::mem::take(&mut reader.lanes);
    let workers: Vec<_> = lanes.into_values().map(|lane| lane.worker).collect();
    if workers.is_empty() {
        return false;
    }
    let all_done = futures_util::future::join_all(workers);
    tokio::pin!(all_done);
    let drain_deadline = tokio::time::sleep(GRACEFUL_DRAIN_DEADLINE);
    tokio::pin!(drain_deadline);
    loop {
        tokio::select! {
            biased;
            _ = &mut all_done => return false,
            () = conn.shutdown.notified() => return false,
            () = wait_force_close(force_close) => return true,
            _ = &mut drain_deadline, if !shutdown_drain => return false,
            msg = stream.recv() => {
                if !handle_drain_message(conn, msg).await {
                    return false;
                }
            }
        }
    }
}

/// The queued downstream close for an upstream close. 1005 names a close frame
/// without a status. 1006 and 1015 never go on the wire: the writer flushes
/// the queued events and then drops the transport, like the upstream did.
fn downstream_close(frame: Option<UpstreamCloseFrame>) -> Message {
    use tokio_tungstenite::tungstenite::protocol::CloseFrame;
    let frame = frame.filter(|frame| frame.code != 1005);
    Message::Close(frame.map(|frame| CloseFrame {
        code: match frame.code {
            1015 => CloseCode::Abnormal,
            code => code.into(),
        },
        reason: frame.reason.into(),
    }))
}

async fn finalize_connection(
    conn: Arc<Connection>,
    mut writer: tokio::task::JoinHandle<()>,
    mut force_closed: bool,
    force_close: &mut Option<watch::Receiver<()>>,
) {
    if !force_closed
        && force_close
            .as_ref()
            .is_some_and(|rx| rx.has_changed().unwrap_or(true))
    {
        force_closed = true;
    }
    if force_closed {
        drop(conn);
        writer.abort();
        let _ = writer.await;
        return;
    }
    let close = downstream_close(conn.take_close_frame());
    let close_charge = conn.outbound_budget.charge_for(1);
    if conn.outbound_budget.try_reserve(close_charge) {
        let sent = tokio::select! {
            biased;
            () = wait_force_close(force_close) => {
                force_closed = true;
                false
            }
            res = Box::pin(tokio::time::timeout(
                WRITE_DEADLINE,
                conn.outbound.send((close, close_charge)),
            )) => matches!(res, Ok(Ok(()))),
        };
        if !sent {
            conn.outbound_budget.release(close_charge);
        }
    }
    drop(conn);
    if force_closed {
        writer.abort();
        let _ = writer.await;
        return;
    }
    let finished = tokio::select! {
        biased;
        () = wait_force_close(force_close) => false,
        res = tokio::time::timeout(WRITE_DEADLINE, &mut writer) => res.is_ok(),
    };
    if !finished {
        writer.abort();
        let _ = writer.await;
    }
}

pub(super) async fn serve_responses_websocket(
    socket: WireSocket,
    state: AppState,
    headers: HeaderMap,
    limits: ResponsesWebsocketLimits,
    identity: ConnectionIdentity,
    mut force_close: Option<watch::Receiver<()>>,
) {
    let _registration =
        crate::app::RequestLogTaskRegistration::new(state.request_log_tasks.clone());
    let stopping = crate::dashboard_handlers::wait_for_shutdown(state.background_shutdown.clone());
    tokio::pin!(stopping);
    let (outbound, outbound_rx) = mpsc::channel(32);
    let (inbound, mut stream) = mpsc::channel(1);
    let outbound_cap = crate::runtime_settings::current()
        .responses_ws_queue_max_bytes
        .max(1);
    let outbound_budget = Arc::new(OutboundBudget::new(outbound_cap));
    log_ws_layout_once();
    let writer = tokio::spawn(pump(socket, inbound, outbound_rx, outbound_budget.clone()));
    let (conn, mut reader) =
        build_connection_state(state, headers, identity, outbound, outbound_budget);
    let mut upstream_close = conn.preserve_connection.subscribe_close();
    let mut upstream_close_open = true;
    let mut notices = conn.preserve_connection.take_notices();

    let max_age = tokio::time::sleep(std::time::Duration::from_secs(limits.max_age_secs as u64));
    tokio::pin!(max_age);
    let mut shutdown_drain = false;
    let mut force_closed = false;

    loop {
        let message = tokio::select! {
            message = stream.recv() => message,
            () = conn.shutdown.notified() => break,
            () = conn.drain_notify.notified() => break,
            changed = upstream_close.changed(), if upstream_close_open => {
                // A dedicated upstream socket closed: stop admitting turns and
                // mirror its close once the active turns end.
                upstream_close_open = changed.is_ok();
                let frame = changed.ok().and_then(|()| upstream_close.borrow_and_update().clone());
                match frame {
                    Some(frame) => {
                        conn.close_with(frame);
                        break;
                    }
                    None => continue,
                }
            }
            notice = recv_notice(&mut notices) => {
                match notice {
                    Some(notice) => {
                        conn.send(&None, notice).await;
                    }
                    None => notices = None,
                }
                continue;
            }
            () = wait_force_close(&mut force_close) => {
                force_closed = true;
                conn.mark_closed();
                break;
            }
            _ = &mut stopping => {
                // Stop accepting new turns and drain in-flight lanes while
                // still watching inbound socket closure for transport cancellation.
                shutdown_drain = true;
                conn.start_drain();
                break;
            }
            _ = &mut max_age => {
                // Report the configured connection lifetime.
                let _ = Box::pin(tokio::time::timeout(
                    WRITE_DEADLINE,
                    conn.send_error(&None, WsError::connection_limit(&format!("{} seconds", limits.max_age_secs))),
                ))
                .await;
                break;
            }
        };
        let Some(message) = message else { break };
        let limits_now = ResponsesWebsocketLimits::current();
        if message.len() > limits_now.message_max_bytes
            || !Box::pin(reader.receive_message(message)).await
        {
            break;
        }
    }

    // On quota exhaustion or server shutdown, stop accepting new turns and let
    // currently active sibling lanes finish cleanly instead of severing in-flight
    // streams, while breaking immediately on transport closure.
    if conn.is_draining() && !conn.is_closed() {
        force_closed = drain_active_lanes(
            &conn,
            &mut reader,
            &mut stream,
            shutdown_drain,
            &mut force_close,
        )
        .await;
    }

    conn.mark_closed();
    if let Ok(active) = conn.active.lock() {
        for turn in active.values() {
            turn.control.send_replace(ResponsesWsControl::Disconnected);
        }
    }
    conn.generating.close();
    drop(reader);
    drop(stream);
    // A dedicated upstream socket never outlives its downstream connection.
    conn.preserve_connection.close().await;
    finalize_connection(conn, writer, force_closed, &mut force_close).await;
}

/// Unscoped upstream errors of the dedicated sockets; pending once closed.
async fn recv_notice(notices: &mut Option<mpsc::Receiver<Value>>) -> Option<Value> {
    match notices {
        Some(rx) => rx.recv().await,
        None => std::future::pending().await,
    }
}

type ParsedWsEvent = (
    Result<Map<String, Value>, WsError>,
    Option<Arc<crate::payload::Payload>>,
);

/// Parses a large (>64 KiB) incoming WS JSON frame directly into a compact
/// `Value` and single shared `Payload` spool file, avoiding multi-MiB DOM
/// spikes on Tokio workers and keeping >64 KiB non-user strings out of RAM.
fn parse_large_ws_event(text: tokio_tungstenite::tungstenite::Utf8Bytes) -> ParsedWsEvent {
    let payload = Arc::new(crate::payload::Payload::default());
    let mut input = crate::payload::JsonInput::new(payload.clone());
    let keep_fallback = text.len() >= 4 * 1024 * 1024;
    let push_res = input.push(text.as_bytes());
    let stream_res = match push_res {
        Ok(()) => {
            if !keep_fallback {
                drop(text);
                return finalize_ws_event(input.finish(), payload, None);
            }
            input.finish()
        }
        Err(err) => Err(err),
    };
    finalize_ws_event(stream_res, payload, Some(text))
}

fn finalize_ws_event(
    res: Result<Value, crate::payload::ReadError>,
    payload: Arc<crate::payload::Payload>,
    fallback_text: Option<tokio_tungstenite::tungstenite::Utf8Bytes>,
) -> ParsedWsEvent {
    let parsed = match res {
        Ok(value) => Ok((value, (!payload.is_empty()).then_some(payload))),
        Err(crate::payload::ReadError::JsonLimit { .. } | crate::payload::ReadError::Spool(_))
            if fallback_text.is_some() =>
        {
            drop(payload);
            let text = fallback_text.unwrap();
            serde_json::from_str::<Value>(text.as_str())
                .map(|value| (value, None))
                .map_err(|err| WsError::invalid(format!("invalid JSON: {err}")))
        }
        Err(err) => Err(WsError::invalid(format!("invalid JSON: {err}"))),
    };
    match parsed {
        Ok((Value::Object(event), payload)) => (Ok(event), payload),
        Ok((_, _)) => (
            Err(WsError::invalid("WebSocket event must be a JSON object")),
            None,
        ),
        Err(err) => (Err(err), None),
    }
}

/// Reader-side state of one connection. Each method returns false when the
/// connection must close.
struct ConnectionReader {
    conn: Arc<Connection>,
    v2_header: bool,
    lanes: HashMap<LaneKey, LaneHandle>,
    named_lanes: usize,
    inbound_bytes: usize,
    first_text: bool,
}

impl ConnectionReader {
    async fn receive_message(&mut self, message: Message) -> bool {
        match message {
            Message::Text(text) => self.receive_text(text).await,
            Message::Binary(_) => {
                self.conn
                    .send_error(
                        &None,
                        WsError::invalid("binary WebSocket messages are not supported"),
                    )
                    .await
            }
            Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => true,
            Message::Close(_) => false,
        }
    }

    async fn receive_text(&mut self, text: tokio_tungstenite::tungstenite::Utf8Bytes) -> bool {
        self.inbound_bytes = self.inbound_bytes.saturating_add(text.len());
        if self.inbound_bytes > ResponsesWebsocketLimits::current().connection_max_bytes {
            let lane = extract_stream_id_from_raw(text.as_str());
            drop(text);
            let _ = self
                .conn
                .send_error(&lane, WsError::connection_limit("inbound byte quota"))
                .await;
            self.conn.start_drain();
            return false;
        }
        let (event, mut payload) = if text.len() > crate::payload::CHUNK
            && !crate::payload::contains_spool_marker_bytes(text.as_bytes())
        {
            match tokio::task::spawn_blocking(move || parse_large_ws_event(text)).await {
                Ok(result) => result,
                Err(_) => (Err(WsError::invalid("invalid JSON")), None),
            }
        } else {
            let event = match serde_json::from_str::<Value>(text.as_str()) {
                Ok(Value::Object(event)) => Ok(event),
                Ok(_) => Err(WsError::invalid("WebSocket event must be a JSON object")),
                Err(err) => Err(WsError::invalid(format!("invalid JSON: {err}"))),
            };
            // Release raw WS frame buffer immediately after parsing.
            drop(text);
            (event, None)
        };
        let kind = event
            .as_ref()
            .ok()
            .and_then(|event| event.get("type"))
            .and_then(Value::as_str)
            .map(str::to_string);
        // An early steer has no active parent. Report the failed control without
        // closing the connection or admitting any other first-turn event.
        if self.first_text && kind.as_deref() != Some("response.steer") {
            self.first_text = false;
            let valid_first = match kind.as_deref() {
                Some("response.create") => true,
                Some("response.append") => !self.v2_header,
                _ => false,
            };
            if !valid_first {
                // WS12: the official first-event contract closes the socket.
                let _ = self
                    .conn
                    .send_error(
                        &None,
                        WsError::new(
                            400,
                            "invalid_websocket_event",
                            FIRST_EVENT_MESSAGE,
                            Some("type"),
                        ),
                    )
                    .await;
                return false;
            }
        }
        match event {
            Ok(mut event) => {
                // Control frames (interrupt/steer) do not flow through Transcript::payload.
                if !matches!(kind.as_deref(), Some("response.create" | "response.append"))
                    && let Some(storage) = payload.take()
                {
                    match expand_json_with_payload::<Map<String, Value>>(
                        Value::Object(event),
                        storage,
                    )
                    .await
                    {
                        Ok(map) => event = map,
                        Err(_) => {
                            return self
                                .conn
                                .send_error(&None, WsError::invalid("invalid JSON"))
                                .await;
                        }
                    }
                }
                self.dispatch_event(kind.as_deref(), event, payload).await
            }
            Err(error) => self.conn.send_error(&None, error).await,
        }
    }

    async fn dispatch_event(
        &mut self,
        kind: Option<&str>,
        event: Map<String, Value>,
        payload: Option<Arc<crate::payload::Payload>>,
    ) -> bool {
        match kind {
            Some(kind @ ("response.create" | "response.append")) => {
                self.enqueue_turn(kind == "response.append", event, payload)
                    .await
            }
            Some("response.interrupt") => match handle_interrupt(&self.conn, &event).await {
                Some(error) => self.conn.send_error(&None, error).await,
                None => true,
            },
            Some("response.steer") => {
                handle_steer(&self.conn, &event).await;
                true
            }
            Some(other) => {
                self.conn
                    .send_error(
                        &None,
                        WsError::invalid(format!("unsupported WebSocket event type '{other}'")),
                    )
                    .await
            }
            None => {
                self.conn
                    .send_error(&None, WsError::invalid("WebSocket event is missing type"))
                    .await
            }
        }
    }

    async fn enqueue_turn(
        &mut self,
        append: bool,
        event: Map<String, Value>,
        payload: Option<Arc<crate::payload::Payload>>,
    ) -> bool {
        if append && !self.v2_header {
            self.conn.v1.store(true, Ordering::Release);
        }
        let lane: LaneKey = match event.get("stream_id") {
            None => None,
            Some(Value::String(stream_id)) if valid_stream_id(stream_id) => Some(stream_id.clone()),
            Some(_) => {
                let error = WsError::new(
                    400,
                    "invalid_stream_id",
                    "The 'stream_id' field must be a non-empty string with at most 256 characters and may only contain letters, numbers, underscores, hyphens, and periods.",
                    Some("stream_id"),
                );
                return self.conn.send_error(&None, error).await;
            }
        };
        if lane.is_some() && !self.lanes.contains_key(&lane) && self.named_lanes >= MAX_NAMED_LANES
        {
            let error = WsError::new(
                400,
                "websocket_stream_limit_reached",
                "This WebSocket connection has reached its maximum number of distinct stream IDs (32). Reuse an existing stream_id or open a new WebSocket connection.",
                Some("stream_id"),
            );
            return self.conn.send_error(&lane, error).await;
        }
        let handle = self.lanes.entry(lane.clone()).or_insert_with(|| {
            if lane.is_some() {
                self.named_lanes += 1;
            }
            if let Ok(mut order) = self.conn.lane_order.lock() {
                let next = order.len();
                order.entry(lane.clone()).or_insert(next);
            }
            spawn_lane(self.conn.clone(), lane.clone())
        });
        // Waiting for a full lane here would starve every sibling's interrupts.
        // Fail the connection rather than emit an out-of-order error on this lane.
        let charge = event
            .values()
            .map(crate::upstream_websocket::resident_value)
            .sum::<usize>()
            + event.keys().map(|k| k.capacity() + 96).sum::<usize>()
            + 128;
        if let Ok(permit) = handle.jobs.try_reserve() {
            let body = if let Some(credit) = crate::upstream_websocket::queue_credit(charge) {
                Some(QueuedBody::Ready(Box::new(ReadyBody {
                    event,
                    payload,
                    _credit: credit,
                })))
            } else {
                let bytes = serde_json::to_vec(&event).expect("valid event JSON");
                drop(event);
                save_ws_snapshot(bytes)
                    .ok()
                    .map(|snap| QueuedBody::Stored(snap, payload))
            };
            if let Some(body) = body {
                permit.send(LaneJob { append, body });
                return true;
            }
        }
        metrics::counter!("monoize_responses_ws_slow_streams_total").increment(1);
        let _ = self
            .conn
            .send_error(&None, WsError::connection_limit("pending turns"))
            .await;
        false
    }
}

#[derive(serde::Deserialize)]
struct StreamIdOnly<'a> {
    #[serde(borrow)]
    stream_id: Option<&'a str>,
}

fn extract_stream_id_from_raw(text: &str) -> LaneKey {
    serde_json::from_str::<StreamIdOnly<'_>>(text)
        .ok()
        .and_then(|ev| ev.stream_id)
        .filter(|id| valid_stream_id(id))
        .map(str::to_owned)
}

fn valid_stream_id(stream_id: &str) -> bool {
    !stream_id.is_empty()
        && stream_id.len() <= MAX_STREAM_ID_LEN
        && stream_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

fn spawn_lane(conn: Arc<Connection>, key: LaneKey) -> LaneHandle {
    let (relay_tx, relay_rx) = mpsc::unbounded_channel::<ResponsesWsRelay>();
    let lane = Arc::new(ResponsesWsLane::new(relay_tx));
    let (jobs, jobs_rx) = mpsc::channel(16);
    let worker = tokio::spawn(run_lane(conn, key, lane, jobs_rx, relay_rx));
    LaneHandle { jobs, worker }
}
