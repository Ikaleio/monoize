mod control;
mod replay;

use super::wire::{FRAME_BUF_SIZE, READ_BUF_SIZE, TungsteniteResponsesWs};
use super::*;
use crate::urp::codec::responses;
use control::{FeederSteering, InterruptDelivery};
use std::pin::Pin;
use std::sync::Weak;

type FrameSender = mpsc::Sender<Result<(String, String), AppError>>;

enum FeedFlow {
    Continue,
    Finish,
    Replay { mux_rejected: bool },
}

enum PreDecidedAction {
    Proceed(String),
    Flow(FeedFlow),
}

struct IdleWatch {
    idle: Duration,
    short: bool,
    coarse: bool,
    check_interval: Duration,
    last_activity: tokio::time::Instant,
    activity_seen: bool,
}

impl IdleWatch {
    fn new(idle: Duration) -> Self {
        let short = idle < Duration::from_secs(2);
        let coarse = idle >= Duration::from_secs(10);
        let check_interval = if coarse {
            (idle / 10).max(Duration::from_secs(1))
        } else {
            idle
        };
        Self {
            idle,
            short,
            coarse,
            check_interval,
            last_activity: tokio::time::Instant::now(),
            activity_seen: false,
        }
    }

    fn on_activity(&mut self, sleep: &mut Pin<&mut tokio::time::Sleep>) {
        if self.short {
            sleep
                .as_mut()
                .reset(tokio::time::Instant::now() + self.idle);
        } else if self.coarse {
            self.activity_seen = true;
        } else {
            self.activity_seen = true;
            self.last_activity = tokio::time::Instant::now();
        }
    }

    fn reset(&mut self, sleep: &mut Pin<&mut tokio::time::Sleep>) {
        self.activity_seen = false;
        self.last_activity = tokio::time::Instant::now();
        sleep
            .as_mut()
            .reset(self.last_activity + self.check_interval);
    }

    fn on_timer_fired(&mut self, sleep: &mut Pin<&mut tokio::time::Sleep>) -> bool {
        if self.coarse {
            let now = tokio::time::Instant::now();
            if self.activity_seen {
                self.activity_seen = false;
                self.last_activity = now;
                sleep.as_mut().reset(now + self.check_interval);
                return true;
            }
            let elapsed = now.saturating_duration_since(self.last_activity);
            if elapsed < self.idle {
                let remaining = self.idle - elapsed;
                sleep
                    .as_mut()
                    .reset(now + remaining.min(self.check_interval));
                return true;
            }
            return false;
        }
        if !self.short && self.activity_seen {
            self.activity_seen = false;
            let elapsed = self.last_activity.elapsed();
            if elapsed < self.idle {
                sleep
                    .as_mut()
                    .reset(tokio::time::Instant::now() + (self.idle - elapsed));
                return true;
            }
        }
        false
    }
}

/// Reads one turn's upstream frames into the stream decoder (WS2d) and handles
/// interruption (WS2g), session reuse fallback (WS2h), and steering (WS2i).
struct TurnFeeder {
    steering: FeederSteering,
    source: ResponsesWsTurnSource,
    turn: ResponsesWsTurn,
    frames: FrameSender,
    timing: Option<timing::PeerTiming>,
    idle: Duration,
    upstream_id: Option<String>,
    terminal_id: Option<String>,
    completed: bool,
    tip: Option<history::Tip>,
    terminal: bool,
    decided: bool,
    replayed: bool,
    buffered: Vec<(String, String, ByteCharge)>,
    interrupt_requested: bool,
    interrupt_delivery: InterruptDelivery,
    control_closed: bool,
    connection_seen: bool,
    decoder_gone: bool,
    control_uncertain: bool,
}

pub(crate) fn spawn_turn_feeder(
    source: ResponsesWsTurnSource,
    turn: ResponsesWsTurn,
    frames: FrameSender,
    idle_timeout_ms: u64,
    started_at: std::time::Instant,
    first_frame: Arc<crate::upstream::reader::FirstFrame>,
) {
    let feeder = TurnFeeder {
        timing: timing::PeerTiming::for_target(&source.target, started_at, first_frame),
        steering: FeederSteering::default(),
        source,
        turn,
        frames,
        idle: Duration::from_millis(idle_timeout_ms.max(1)),
        upstream_id: None,
        terminal_id: None,
        completed: false,
        tip: None,
        terminal: false,
        decided: false,
        replayed: false,
        buffered: Vec::new(),
        interrupt_requested: false,
        interrupt_delivery: InterruptDelivery::Unsent,
        control_closed: false,
        connection_seen: false,
        decoder_gone: false,
        control_uncertain: false,
    };
    feeder.turn.state.feeders.fetch_add(1, Ordering::AcqRel);
    let work = feeder.run();
    static LAYOUT: std::sync::Once = std::sync::Once::new();
    LAYOUT.call_once(|| {
        tracing::debug!(
            socket_bytes = size_of::<TungsteniteResponsesWs>(),
            slot_bytes = size_of::<ResponsesWsSlot>(),
            lease_bytes = size_of::<pool::Lease>(),
            anchor_bytes = size_of::<pool::Anchor>(),
            feeder_future_bytes = std::mem::size_of_val(&work),
            wire_read_bytes = FRAME_BUF_SIZE + READ_BUF_SIZE,
            "Responses upstream WS inline layout (excludes heap allocations)"
        )
    });
    crate::payload::spawn(work);
}

async fn recv_steer(rx: &mut Option<mpsc::Receiver<Value>>) -> Option<Value> {
    match rx {
        Some(rx) => rx.recv().await,
        None => std::future::pending().await,
    }
}

struct Feeding(Arc<ResponsesWsTurnState>);
impl Drop for Feeding {
    fn drop(&mut self) {
        self.0.feeder_finished();
    }
}

impl TurnFeeder {
    async fn run(mut self) {
        let _feeding = Feeding(self.turn.state.clone());
        self.turn.client_metadata = None;
        if self.turn.is_disconnected() || *self.turn.control.borrow() != ResponsesWsControl::Running
        {
            self.interrupt_requested = true;
        }
        let keep = self.read_frames().await && !self.control_uncertain;
        self.steering.receiver = None;
        Box::pin(self.finish(keep && self.terminal)).await;
        let lane = self.turn.lane.clone();
        // A stashed successor is read by its own turn, not by the idle watcher.
        if self.source.slot.session.is_some() && self.source.slot.stashed.is_empty() {
            tokio::spawn(watch_idle_session(self.source.slot, lane));
        }
    }

    async fn drain_stashed(&mut self) -> bool {
        for text in std::mem::take(&mut self.source.slot.stashed) {
            if matches!(
                self.feed_frame(UpstreamFrame::text(text)).await,
                FeedFlow::Finish
            ) {
                return true;
            }
        }
        false
    }

    async fn fail_idle_timeout(&mut self) {
        if !self.terminal {
            Box::pin(self.fail(
                StatusCode::GATEWAY_TIMEOUT,
                "upstream_websocket_delivery_unknown",
                format!(
                    "upstream stream idle for {}ms without data",
                    self.idle.as_millis()
                ),
            ))
            .await;
        }
    }

    /// A dedicated socket's close belongs to the downstream connection: the
    /// handler closes it with the same status instead of reporting an error.
    fn record_upstream_close(&mut self) {
        if self.turn.detached {
            return;
        }
        let Some(frame) = self
            .source
            .session
            .as_mut()
            .and_then(|session| session.take_close_frame())
        else {
            return;
        };
        if !self.terminal {
            self.turn.state.set_upstream_close(frame);
        } else if let Some(sink) = self.source.slot.close_sink.as_ref().and_then(Weak::upgrade) {
            sink.publish_close(frame);
        }
    }

    /// A dedicated socket serves only this downstream connection. Once the
    /// connection is gone, close the socket instead of interrupting upstream.
    async fn abandon_dedicated(&mut self) -> bool {
        if self.source.multiplexed || self.turn.detached {
            return false;
        }
        let preserve = self.source.slot.preserve.is_some();
        self.drop_session().await;
        self.source.slot.forget_session_state();
        if preserve && let Some(connection) = &self.turn.preserve_connection {
            connection.close().await;
        }
        true
    }

    async fn fail_stream_closed(&mut self, result: Result<Option<UpstreamFrame>, String>) {
        self.record_upstream_close();
        if !self.terminal {
            let message = match result {
                Err(reason) if self.source.multiplexed => reason,
                _ => "upstream WebSocket closed before a terminal event".to_string(),
            };
            Box::pin(self.fail(
                StatusCode::BAD_GATEWAY,
                "upstream_websocket_delivery_unknown",
                message,
            ))
            .await;
        }
    }

    async fn read_frames(&mut self) -> bool {
        if self.turn.is_disconnected() && self.abandon_dedicated().await {
            return false;
        }
        if self.drain_stashed().await {
            return true;
        }
        let mut watch = IdleWatch::new(self.idle);
        let idle_sleep = tokio::time::sleep(watch.check_interval);
        tokio::pin!(idle_sleep);
        loop {
            let Some(session) = self.source.session.as_mut() else {
                return false;
            };
            let next = tokio::select! {
                biased;
                changed = self.turn.control.changed(), if !self.interrupt_requested && !self.control_closed => {
                    match changed {
                        // The handler drops the sender when the downstream turn
                        // ends; that is not an interruption.
                        Err(_) => self.control_closed = true,
                        Ok(()) => {
                            let control = *self.turn.control.borrow();
                            if control == ResponsesWsControl::Disconnected
                                && Box::pin(self.abandon_dedicated()).await
                            {
                                return false;
                            }
                            if control != ResponsesWsControl::Running {
                                self.interrupt_requested = true;
                                Box::pin(self.send_interrupt_if_ready()).await;
                            }
                        }
                    }
                    continue;
                }
                changed = self.turn.connection_closed.changed(), if !self.connection_seen && !self.turn.detached => {
                    if changed.is_err() || *self.turn.connection_closed.borrow() {
                        self.connection_seen = true;
                        if self.terminal {
                            // Only steering follow-ups remain; nobody can receive them.
                            return false;
                        }
                        if Box::pin(self.abandon_dedicated()).await {
                            return false;
                        }
                        self.interrupt_requested = true;
                        Box::pin(self.send_interrupt_if_ready()).await;
                    }
                    continue;
                }
                steer = recv_steer(&mut self.steering.receiver), if self.steering.receiver.is_some() && !self.interrupt_requested && !self.terminal => {
                    match steer {
                        Some(steer) => {
                            self.steering.pending_steers.push_back(steer);
                            Box::pin(self.send_steers_if_ready()).await;
                        }
                        None => self.steering.receiver = None,
                    }
                    continue;
                }
                next = session.next_frame() => Ok(next),
                () = &mut idle_sleep => {
                    if watch.on_timer_fired(&mut idle_sleep) {
                        continue;
                    }
                    Err(())
                }
            };
            match next {
                Err(()) => {
                    self.fail_idle_timeout().await;
                    return false;
                }
                Ok(Ok(Some(frame))) => {
                    watch.on_activity(&mut idle_sleep);
                    match self.feed_frame(frame).await {
                        FeedFlow::Continue => {}
                        FeedFlow::Finish => return true,
                        FeedFlow::Replay { mux_rejected } => {
                            if !Box::pin(self.replay(mux_rejected)).await {
                                return false;
                            }
                            watch.reset(&mut idle_sleep);
                        }
                    }
                }
                Ok(result) => {
                    self.fail_stream_closed(result).await;
                    return false;
                }
            }
        }
    }

    /// Every feeder failure is a gateway-side transport failure (5xx).
    async fn fail(&mut self, status: StatusCode, code: &str, message: String) {
        let error = AppError::new(status, code.to_string(), message).with_type("server_error");
        let _ = self.frames.send(Err(error)).await;
    }

    fn public_id_for(&self, upstream_id: &str) -> Option<String> {
        self.source.slot.public_ids.get(upstream_id).cloned()
    }

    fn relay(&self, value: Value) {
        if !self.turn.detached && !self.turn.lane.relay_event(value, self.terminal) {
            metrics::counter!("monoize_responses_ws_slow_streams_total").increment(1);
        }
    }

    /// Binary messages are opaque: relay them verbatim and never decode them.
    async fn relay_binary(&mut self, data: bytes::Bytes) -> FeedFlow {
        if !self.turn.detached && self.turn.lane.relay_binary(data) {
            // Client-visible output rules out replay and Channel failover.
            self.decided = true;
            self.source.payload = None;
            return FeedFlow::Continue;
        }
        if !self.terminal {
            Box::pin(self.fail(
                StatusCode::BAD_GATEWAY,
                "upstream_websocket_delivery_unknown",
                "upstream WebSocket sent a binary frame".into(),
            ))
            .await;
        }
        FeedFlow::Finish
    }

    fn classify_pre_decided_replay(&mut self, value: &Value) -> Option<FeedFlow> {
        if self.replayed {
            return None;
        }
        let code = value.pointer("/error/code").and_then(Value::as_str);
        let param = value
            .pointer("/error/param")
            .and_then(Value::as_str)
            .or_else(|| {
                // Some compatible servers put the field only in their
                // validation message. Never infer rejection from a substring.
                (code == Some("unsupported_parameter")).then_some(())?;
                value
                    .pointer("/error/message")?
                    .as_str()?
                    .strip_prefix("Unsupported field: ")
            });
        let unsupported = matches!(
            code,
            Some("unsupported_parameter" | "unknown_parameter" | "invalid_request_error")
        );
        if self.source.payload.is_none() {
            self.replayed = true;
        }
        if self.source.multiplexed && unsupported && param == Some("stream_id") {
            if let Some(route) = self.source.slot.route {
                self.source.target.pool.reject_mux(route);
            }
            if !self.replayed {
                return Some(FeedFlow::Replay { mux_rejected: true });
            }
        }
        // The full input replaces the delta whenever this connection holds the
        // complete history, even for a parent the client named. Only an
        // external parent leaves Monoize without that history, so the upstream
        // verdict stands.
        if !self.replayed
            && self.source.incremental
            && self.turn.external_parent.is_none()
            && (code == Some("previous_response_not_found")
                || (unsupported && param == Some("previous_response_id")))
        {
            return Some(FeedFlow::Replay {
                mux_rejected: false,
            });
        }
        None
    }

    async fn handle_pre_decided(
        &mut self,
        kind: &str,
        value: &Value,
        text: String,
    ) -> PreDecidedAction {
        // A response reference or usage, even on a control frame, rules out
        // both transport replay and dispatching the create on another Channel.
        let associated = value.get("response").is_some()
            || value.get("usage").is_some()
            || value.pointer("/error/usage").is_some()
            || value.pointer("/error/response_id").is_some()
            || find_response_id(value).is_some();
        if kind == "error"
            && !associated
            && self.turn.successor.is_none()
            && !self.control_uncertain
            && !self.interrupt_requested
            && !self.turn.is_disconnected()
            && *self.turn.control.borrow() == ResponsesWsControl::Running
        {
            if let Some(flow) = self.classify_pre_decided_replay(value) {
                return PreDecidedAction::Flow(flow);
            }
            self.turn
                .state
                .create_rejected
                .store(true, Ordering::Release);
        }
        if !associated && !kind.starts_with("response.") && kind != "error" {
            if self.source.incremental || self.source.multiplexed {
                let credit = queue_credit(text.capacity() + kind.len() + 96);
                if self.buffered.len() == 256 || credit.is_none() {
                    Box::pin(self.fail(
                        StatusCode::BAD_GATEWAY,
                        "upstream_websocket_delivery_unknown",
                        "too many pre-response control frames".into(),
                    ))
                    .await;
                    return PreDecidedAction::Flow(FeedFlow::Finish);
                }
                self.buffered.push((kind.to_owned(), text, credit.unwrap()));
            } else {
                self.forward(kind.to_owned(), text).await;
            }
            return PreDecidedAction::Flow(FeedFlow::Continue);
        }
        self.decided = true;
        metrics::histogram!("monoize_responses_ws_first_frame_seconds")
            .record(self.source.sent_at.elapsed().as_secs_f64());
        self.source.payload = None;
        for (buffered_kind, buffered_text, _credit) in std::mem::take(&mut self.buffered) {
            self.forward(buffered_kind, buffered_text).await;
        }
        PreDecidedAction::Proceed(text)
    }

    async fn handle_response_created(
        &mut self,
        value: &mut Value,
        text: &mut String,
    ) -> Option<FeedFlow> {
        if let Some(timing) = self.timing.take() {
            timing.consume(value, text, self.source.sent_at);
        }
        let id = value.pointer("/response/id").and_then(Value::as_str)?;
        if self.upstream_id.is_some() || id.is_empty() || id.len() > 512 {
            Box::pin(self.fail(
                StatusCode::BAD_GATEWAY,
                "upstream_websocket_delivery_unknown",
                "invalid or repeated response.created".into(),
            ))
            .await;
            return Some(FeedFlow::Finish);
        }
        if self.source.slot.public_ids.len() >= 64 {
            self.source.slot.public_ids.clear();
        }
        self.upstream_id = Some(id.to_string());
        // A rejected attempt must leave the downstream steering queue for the winner.
        self.steering.receiver = self.turn.steer.lock().ok().and_then(|mut rx| rx.take());
        // The upstream id is the public id unless the handler set an alias first.
        let public = self.turn.state.public_response_id().unwrap_or_else(|| {
            self.turn.state.set_public_response_id(id.to_string());
            id.to_string()
        });
        self.source.slot.public_ids.insert(id.to_string(), public);
        Box::pin(self.send_interrupt_if_ready()).await;
        Box::pin(self.send_steers_if_ready()).await;
        None
    }

    fn try_fast_forward(&self, text: &str, hot_kind: Option<&'static str>) -> Option<String> {
        if !self.decided || self.terminal || self.upstream_id.is_none() {
            return None;
        }
        if let Some(kind) = hot_kind {
            return Some(kind.to_owned());
        }
        let ev = inspect_top_level_event(text)?;
        (is_hot_midstream_event(ev.kind) && !ev.has_response_field).then(|| ev.kind.to_owned())
    }

    async fn feed_frame(&mut self, frame: UpstreamFrame) -> FeedFlow {
        let UpstreamFrame {
            mut text,
            hot_kind,
            parsed,
            binary,
        } = frame;
        if let Some(data) = binary {
            return Box::pin(self.relay_binary(data)).await;
        }
        // Zero-DOM fast path for hot mid-stream delta/item frames after
        // `response.created` and before terminal: avoids allocating a full
        // `serde_json::Value` tree and re-scanning frames already tagged by mux.
        if parsed.is_none()
            && let Some(kind) = self.try_fast_forward(&text, hot_kind)
        {
            self.forward(kind, text).await;
            return FeedFlow::Continue;
        }
        let Some(mut value) = parsed
            .map(|boxed| *boxed)
            .or_else(|| serde_json::from_str(&text).ok())
        else {
            self.decided = true;
            self.source.payload = None;
            if !self.terminal {
                Box::pin(self.fail(
                    StatusCode::BAD_GATEWAY,
                    "upstream_websocket_delivery_unknown",
                    "invalid upstream WebSocket frame".into(),
                ))
                .await;
            }
            return FeedFlow::Finish;
        };
        let kind = value
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        capture_turn_state(&mut self.source.slot, &value);
        if !kind.starts_with("response.")
            && kind != "error"
            && let Some(id) = find_response_id(&value)
            && self.source.slot.public_ids.contains_key(id)
            && self.upstream_id.as_deref() != Some(id)
        {
            // A late notification of an earlier response on this session keeps
            // its own public id and never enters this turn's decoder.
            map_known_response_ids(&mut value, &self.source.slot.public_ids);
            self.relay(value);
            return FeedFlow::Continue;
        }
        match kind.as_str() {
            "response.interrupt.accepted" | "response.interrupt.failed" => {
                Box::pin(self.interrupt_acknowledgement(&kind, value)).await;
                return FeedFlow::Continue;
            }
            "response.steer.accepted" | "response.steer.pending" | "response.steer.failed" => {
                return self.steer_acknowledgement(&kind, value);
            }
            _ => {}
        }
        if Box::pin(self.reject_unsupported_interrupt(&kind, &value)).await {
            return FeedFlow::Continue;
        }
        if self.reject_unsupported_steer(&kind, &value) {
            return self.after_frame();
        }
        if self.terminal {
            return self.post_terminal_frame(&kind, value, text);
        }
        if !self.decided {
            match self.handle_pre_decided(&kind, &value, text).await {
                PreDecidedAction::Flow(flow) => return flow,
                PreDecidedAction::Proceed(returned) => text = returned,
            }
        }
        if kind == "response.created"
            && let Some(flow) = self.handle_response_created(&mut value, &mut text).await
        {
            return flow;
        }
        if let Some(id) = value.pointer("/response/id").and_then(Value::as_str)
            && (id.len() > 512
                || self
                    .upstream_id
                    .as_deref()
                    .is_some_and(|current| current != id))
        {
            Box::pin(self.fail(
                StatusCode::BAD_GATEWAY,
                "upstream_websocket_delivery_unknown",
                "unexpected upstream response id".into(),
            ))
            .await;
            return FeedFlow::Finish;
        }
        self.capture_terminal(&kind, &mut value);
        drop(value);
        self.forward(kind, text).await;
        self.after_frame()
    }

    fn post_terminal_frame(&mut self, kind: &str, mut value: Value, text: String) -> FeedFlow {
        if kind == "response.created" && !self.steering.accepted_steers.is_empty() {
            self.source.slot.stashed.push(text);
            self.steering.successor = true;
            return FeedFlow::Finish;
        }
        if !kind.starts_with("response.") && kind != "error" {
            map_known_response_ids(&mut value, &self.source.slot.public_ids);
            self.relay(value);
        }
        FeedFlow::Continue
    }

    fn capture_terminal(&mut self, kind: &str, value: &mut Value) {
        let terminal = event::is_terminal_response_event(kind) || kind == "error";
        if terminal {
            self.terminal = true;
            self.completed = matches!(kind, "response.completed" | "response.done")
                && !self.interrupt_requested
                && !self.turn.warmup
                && !self.decoder_gone
                && value
                    .pointer("/response/status")
                    .and_then(Value::as_str)
                    .is_none_or(|s| s == "completed");
            self.terminal_id = value
                .pointer("/response/id")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| self.upstream_id.clone());
            if matches!(kind, "error" | "response.failed") {
                self.terminal_id = None;
                self.source.basis = None;
                return;
            }
            if !self.steers_resolved() || self.interrupt_requested || self.decoder_gone {
                self.source.basis = None;
            } else if let Some(items) = value
                .pointer_mut("/response/output")
                .and_then(Value::as_array_mut)
            {
                if !items.is_empty()
                    && let Some(basis) = self.source.basis.take()
                {
                    let output = responses::read_items(std::mem::take(items));
                    let replays_calls = self.completed && !self.turn.detached;
                    self.tip = basis.completed(output, replays_calls);
                }
            } else {
                // A missing output snapshot is not evidence of an empty one.
                self.source.basis = None;
            }
        }
    }

    fn after_frame(&self) -> FeedFlow {
        if self.terminal && self.steers_resolved() {
            FeedFlow::Finish
        } else {
            FeedFlow::Continue
        }
    }

    async fn forward(&mut self, kind: String, text: String) {
        if self.decoder_gone {
            return;
        }
        if self.frames.send(Ok((kind, text))).await.is_err() {
            // The pipeline stopped reading; stop upstream work but keep reading
            // to the terminal so the session stays reusable.
            self.decoder_gone = true;
            self.interrupt_requested = true;
            self.send_interrupt_if_ready().await;
        }
    }
}
