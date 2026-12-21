use super::*;

/// Converts one turn's pipeline SSE body into WebSocket events (WS4, WS12a,
/// WS12c, WS19, WS5a).
pub(super) struct TurnBridge {
    pub(super) oversized: bool,
    pub(super) conn: Arc<Connection>,
    pub(super) limits: ResponsesWebsocketLimits,
    pub(super) key: LaneKey,
    /// The turn's internal handle until `response.created` names the upstream id.
    pub(super) public_id: String,
    pub(super) control: watch::Receiver<ResponsesWsControl>,
    pub(super) state: Arc<ResponsesWsTurnState>,
    pub(super) input_items: usize,
    pub(super) input_bytes: usize,
}

#[derive(Default)]
struct BridgeTracker {
    saw_created: bool,
    created: Option<Snapshot>,
    done_items: BTreeMap<u64, Snapshot>,
    done_bytes: usize,
    next_sequence: Option<i64>,
    /// WS4b: this response's relays waiting for its lifecycle barrier.
    held: Vec<ResponsesWsRelay>,
    outcome: TurnOutcome,
    failed: bool,
}

impl BridgeTracker {
    /// Codex can hide a delta's number without removing its sequence slot.
    /// Unnumbered provider notifications, in contrast, do not take a slot.
    fn advance_sequence(&mut self, kind: &str, sequence: Option<i64>) -> Option<i64> {
        let next = self.next_sequence.or(sequence)?;
        if sequence.is_some()
            || matches!(
                kind,
                "response.output_text.delta" | "response.custom_tool_call_input.delta"
            )
        {
            self.next_sequence = Some(next + 1);
        }
        sequence.map(|_| next)
    }
}

enum BridgeFlow {
    Continue,
    Disconnected,
}

#[derive(Default)]
struct BridgeInput {
    buffer: Vec<u8>,
    scanned: usize,
    tracker: BridgeTracker,
    interrupt_pending: bool,
    control_closed: bool,
}

impl BridgeInput {
    fn should_interrupt(&self) -> bool {
        self.interrupt_pending
            && self.tracker.created.is_some()
            && self.tracker.outcome.status.is_none()
            && !self.tracker.failed
    }
}

enum BridgeStep {
    Continue,
    Interrupt,
    End(Box<TurnOutcome>),
}

impl TurnBridge {
    pub(super) async fn run(
        mut self,
        response: Response,
        relay: &mut mpsc::UnboundedReceiver<ResponsesWsRelay>,
        sequences: &mut HashMap<String, i64>,
    ) -> TurnOutcome {
        let mut outcome = self.stream(response, relay, sequences).await;
        if outcome.status.is_none() && !outcome.disconnected {
            mirror_upstream_close(&self.conn, &self.state);
        }
        outcome.public_id = Some(self.public_id);
        outcome
    }

    async fn stream(
        &mut self,
        response: Response,
        relay: &mut mpsc::UnboundedReceiver<ResponsesWsRelay>,
        sequences: &mut HashMap<String, i64>,
    ) -> TurnOutcome {
        let mut body = response.into_body().into_data_stream();
        let mut input = BridgeInput::default();
        loop {
            let chunk = tokio::select! {
                biased;
                changed = self.control.changed(), if !input.control_closed => {
                    match changed {
                        Err(_) => input.control_closed = true,
                        Ok(()) => {
                            match *self.control.borrow_and_update() {
                                ResponsesWsControl::Disconnected => {
                                    return TurnOutcome { disconnected: true, ..TurnOutcome::default() };
                                }
                                ResponsesWsControl::Interrupt
                                    if self.state.upstream_kind() != UPSTREAM_KIND_WEBSOCKET =>
                                {
                                    input.interrupt_pending = true;
                                }
                                _ => {}
                            }
                        }
                    }
                    if input.should_interrupt() {
                        return Box::pin(self.emulate_interrupt(body, input.tracker)).await;
                    }
                    continue;
                }
                () = self.state.interrupt_fallback.notified(), if !input.interrupt_pending => {
                    input.interrupt_pending = true;
                    if input.should_interrupt() {
                        return Box::pin(self.emulate_interrupt(body, input.tracker)).await;
                    }
                    continue;
                }
                value = relay.recv() => {
                    if let Some(value) = value
                        && !self.accept_relay(value, &mut input.tracker, sequences).await
                    {
                        return TurnOutcome { disconnected: true, ..TurnOutcome::default() };
                    }
                    continue;
                }
                chunk = body.next() => match chunk {
                    Some(chunk) => chunk,
                    None => break,
                },
            };
            let chunk = match chunk {
                Ok(chunk) => chunk,
                Err(err) => {
                    tracing::debug!(error = %err, "Responses WebSocket SSE bridge read failed");
                    return Box::pin(self.read_failure(input.tracker)).await;
                }
            };
            match self.process_chunk(&chunk, &mut input).await {
                BridgeStep::Continue => {}
                BridgeStep::Interrupt => {
                    return Box::pin(self.emulate_interrupt(body, input.tracker)).await;
                }
                BridgeStep::End(outcome) => return *outcome,
            }
        }
        self.finish_stream(input).await
    }

    /// The pipeline aborts its body when the upstream transport breaks
    /// mid-stream. The client observes the same break: the upstream close
    /// code, else 1006 without a close frame. No error event or terminal.
    async fn read_failure(&self, mut tracker: BridgeTracker) -> TurnOutcome {
        if tracker.outcome.status.is_none()
            && !tracker.failed
            && !mirror_upstream_close(&self.conn, &self.state)
        {
            self.conn.close_with(UpstreamCloseFrame {
                code: 1006,
                reason: String::new(),
            });
        }
        let _ = self.release_relays(&mut tracker, true).await;
        tracker.outcome.status = None;
        tracker.outcome.next_sequence = tracker.next_sequence;
        tracker.outcome
    }

    async fn process_frames(
        &mut self,
        buf: &[u8],
        scanned: &mut usize,
        input_tracker: &mut BridgeTracker,
        interrupt_pending: bool,
    ) -> Result<usize, BridgeStep> {
        let mut start = 0usize;
        while let Some(end) = frame_end(buf, scanned) {
            if end - start > self.limits.sse_frame_max_bytes {
                let _ = self
                    .conn
                    .send_error(&self.key, WsError::parser_limit())
                    .await;
                return Err(BridgeStep::End(Box::default()));
            }
            let data = parse_sse_data_frame(&buf[start..end]);
            start = end;
            let Some(data) = data else { continue };
            if let BridgeFlow::Disconnected = self.forward_event(&data, input_tracker).await {
                return Err(BridgeStep::End(Box::new(TurnOutcome {
                    disconnected: true,
                    ..TurnOutcome::default()
                })));
            }
            if !self.release_relays(input_tracker, false).await {
                return Err(BridgeStep::End(Box::new(TurnOutcome {
                    disconnected: true,
                    ..TurnOutcome::default()
                })));
            }
            if interrupt_pending
                && input_tracker.created.is_some()
                && input_tracker.outcome.status.is_none()
                && !input_tracker.failed
            {
                return Err(BridgeStep::Interrupt);
            }
        }
        if buf.len() - start > self.limits.sse_frame_max_bytes {
            let _ = self
                .conn
                .send_error(&self.key, WsError::parser_limit())
                .await;
            return Err(BridgeStep::End(Box::default()));
        }
        Ok(start)
    }

    async fn process_chunk(&mut self, chunk: &[u8], input: &mut BridgeInput) -> BridgeStep {
        // Zero-copy fast path: when no partial frame is buffered, process
        // complete SSE frames directly out of `chunk` without ever allocating
        // or copying into `input.buffer`.
        if input.buffer.is_empty() {
            if chunk.len() > self.limits.sse_buffer_max_bytes {
                let _ = self
                    .conn
                    .send_error(&self.key, WsError::parser_limit())
                    .await;
                return BridgeStep::End(Box::default());
            }
            let mut scanned = 0usize;
            let start = match self
                .process_frames(
                    chunk,
                    &mut scanned,
                    &mut input.tracker,
                    input.interrupt_pending,
                )
                .await
            {
                Ok(start) => start,
                Err(step) => return step,
            };
            let tail = &chunk[start..];
            if !tail.is_empty() {
                input.buffer.extend_from_slice(tail);
                input.scanned = input.buffer.len();
            }
            return BridgeStep::Continue;
        }

        if input.buffer.len().saturating_add(chunk.len()) > self.limits.sse_buffer_max_bytes {
            let _ = self
                .conn
                .send_error(&self.key, WsError::parser_limit())
                .await;
            return BridgeStep::End(Box::default());
        }
        input.buffer.extend_from_slice(chunk);
        let start = match self
            .process_frames(
                &input.buffer,
                &mut input.scanned,
                &mut input.tracker,
                input.interrupt_pending,
            )
            .await
        {
            Ok(start) => start,
            Err(step) => return step,
        };
        if start > 0 {
            if start == input.buffer.len() {
                if input.buffer.capacity() > 2048 {
                    input.buffer = Vec::new();
                } else {
                    input.buffer.clear();
                }
                input.scanned = 0;
            } else {
                input.buffer.drain(..start);
                input.scanned -= start;
                if input.buffer.capacity() > 8192 && input.buffer.len() < 4096 {
                    input.buffer.shrink_to(4096);
                }
            }
        }
        BridgeStep::Continue
    }

    async fn finish_stream(&mut self, mut input: BridgeInput) -> TurnOutcome {
        if let Some(data) = parse_sse_data_frame(&input.buffer)
            && let BridgeFlow::Disconnected = self.forward_event(&data, &mut input.tracker).await
        {
            return TurnOutcome {
                disconnected: true,
                ..TurnOutcome::default()
            };
        }
        if !self.release_relays(&mut input.tracker, true).await {
            return TurnOutcome {
                disconnected: true,
                ..TurnOutcome::default()
            };
        }
        if input.tracker.failed {
            input.tracker.outcome.status = None;
        }
        input.tracker.outcome.next_sequence = input.tracker.next_sequence;
        input.tracker.outcome
    }

    fn retainable(&self, output: &TerminalOutput) -> bool {
        !self.oversized && output.fits(&self.limits, self.input_items, self.input_bytes)
    }

    /// WS4b: orders a relay into the egress of the response it names. This
    /// response's relays wait for their lifecycle barrier; an earlier response's
    /// go out now, numbered from that response's own counter.
    async fn accept_relay(
        &self,
        relay: ResponsesWsRelay,
        tracker: &mut BridgeTracker,
        sequences: &mut HashMap<String, i64>,
    ) -> bool {
        match relay_response_id(&relay.value) {
            Some(id) if self.names_this_response(&id) => {
                if !tracker.saw_created || (relay.post_terminal && !Self::ended(tracker)) {
                    tracker.held.push(relay);
                    true
                } else {
                    self.forward_relay(relay.value, tracker).await
                }
            }
            _ => forward_relay(&self.conn, &self.key, relay, sequences).await,
        }
    }

    /// The feeder learns the upstream id before this bridge reads its
    /// `response.created`, so its relays may name the id first.
    fn names_this_response(&self, id: &str) -> bool {
        id == self.public_id
            || self
                .state
                .public_response_id()
                .is_some_and(|public| public == id)
    }

    /// Adopts the upstream `response.id` as this turn's public id, so controls
    /// naming it reach the turn before the client sees `response.created`.
    fn adopt_public_id(&mut self, id: &str) {
        if id.is_empty() || id == self.public_id {
            return;
        }
        self.state.set_public_response_id(id.to_owned());
        if let Ok(mut active) = self.conn.active.lock()
            && let Some(turn) = active.get_mut(&self.key)
            && Arc::ptr_eq(&turn.state, &self.state)
        {
            turn.public_id = id.to_owned();
        }
        self.public_id = id.to_owned();
    }

    fn ended(tracker: &BridgeTracker) -> bool {
        tracker.outcome.status.is_some() || tracker.failed
    }

    /// WS4b: sends held relays whose barrier passed. At the end of the stream the
    /// rest go out, unless the response never reached the client.
    async fn release_relays(&self, tracker: &mut BridgeTracker, finished: bool) -> bool {
        if tracker.held.is_empty() {
            return true;
        }
        if !tracker.saw_created {
            if finished {
                tracker.held.clear();
            }
            return true;
        }
        let ended = finished || Self::ended(tracker);
        let (release, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut tracker.held)
            .into_iter()
            .partition(|relay| ended || !relay.post_terminal);
        tracker.held = keep;
        for relay in release {
            if !self.forward_relay(relay.value, tracker).await {
                return false;
            }
        }
        true
    }

    /// Interleaves a relayed acknowledgement into this response's sequence.
    async fn forward_relay(&self, mut value: Value, tracker: &mut BridgeTracker) -> bool {
        let kind = value
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if (kind.starts_with("response.interrupt.") || kind.starts_with("response.steer."))
            && let Some(object) = value.as_object_mut()
        {
            let sequence = tracker.next_sequence.unwrap_or(0);
            object.insert("sequence_number".to_string(), json!(sequence));
            tracker.next_sequence = Some(sequence + 1);
        }
        self.conn.send(&self.key, value).await
    }

    async fn limit_failure(&self, tracker: &mut BridgeTracker) -> BridgeFlow {
        tracker.failed = true;
        tracker.done_items.clear();
        tracker.created = None;
        if self
            .conn
            .send_error(&self.key, WsError::parser_limit())
            .await
        {
            BridgeFlow::Continue
        } else {
            BridgeFlow::Disconnected
        }
    }

    async fn try_fast_passthrough(
        &self,
        data: &str,
        tracker: &mut BridgeTracker,
    ) -> Option<BridgeFlow> {
        if !tracker.saw_created || self.key.is_some() {
            return None;
        }
        let trimmed = data.trim();
        let ev = crate::upstream_websocket::inspect_top_level_event(trimmed)?;
        if !crate::upstream_websocket::is_hot_midstream_event(ev.kind)
            || ev.has_response_field
            || ev.has_stream_id
            || !ev
                .sequence_number
                .is_none_or(|seq| tracker.next_sequence.is_none_or(|next| next == seq))
        {
            return None;
        }
        tracker.advance_sequence(ev.kind, ev.sequence_number);
        Some(if self.conn.send_text(trimmed.to_owned()).await {
            BridgeFlow::Continue
        } else {
            BridgeFlow::Disconnected
        })
    }

    async fn record_output_item_done(
        &self,
        event: &Value,
        tracker: &mut BridgeTracker,
    ) -> Option<BridgeFlow> {
        let (Some(index), Some(item)) = (
            event.get("output_index").and_then(Value::as_u64),
            event.get("item"),
        ) else {
            return None;
        };
        // Used only to emulate interrupts. Never grow a second URP
        // tree or permit an unbounded run of distinct item indices.
        let bytes = serde_json::to_vec(item).expect("output JSON");
        let old = tracker.done_items.get(&index).map_or(0, Snapshot::len);
        let total = (tracker.done_bytes - old).saturating_add(bytes.len());
        if total > self.limits.sse_buffer_max_bytes
            || (old == 0 && tracker.done_items.len() >= self.limits.history_max_items)
        {
            return Some(self.limit_failure(tracker).await);
        }
        let Ok(saved) = save_ws_snapshot(bytes) else {
            return Some(self.limit_failure(tracker).await);
        };
        tracker.done_bytes = total;
        tracker.done_items.insert(index, saved);
        None
    }

    fn record_terminal_event(&self, kind: &str, event: &mut Value, tracker: &mut BridgeTracker) {
        tracker.done_items.clear();
        tracker.done_bytes = 0;
        tracker.created = None;
        let response = event.get("response");
        let status = response
            .and_then(|response| response.get("status"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| kind.trim_start_matches("response.").to_string());
        let output = response
            .and_then(|response| response.get("output"))
            .and_then(Value::as_array)
            .map(|items| TerminalOutput::new(items))
            .unwrap_or_default();
        if kind == "response.failed" {
            tracker.failed = true;
        } else {
            let retainable = self.retainable(&output);
            // WS4: v1 `response.done` marks an appendable response.
            if kind == "response.completed" && self.conn.is_v1() && retainable {
                event["type"] = json!("response.done");
                tracker.outcome.appendable = true;
            }
        }
        tracker.outcome.status = Some(status);
        tracker.outcome.output = output;
    }

    async fn forward_event(&mut self, data: &str, tracker: &mut BridgeTracker) -> BridgeFlow {
        if data == "[DONE]" || Self::ended(tracker) {
            return BridgeFlow::Continue;
        }
        // Zero-DOM pass-through for hot mid-stream events on the default lane
        // after `response.created`: avoids building a `Value` tree when no
        // field insertion or sequence renumbering applies.
        if let Some(flow) = self.try_fast_passthrough(data, tracker).await {
            return flow;
        }
        let Ok(mut event) = serde_json::from_str::<Value>(data) else {
            return BridgeFlow::Continue;
        };
        let kind = event
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        // Relayed acknowledgements also occupy slots in this public response.
        let sequence = event.get("sequence_number").and_then(Value::as_i64);
        if let Some(next) = tracker.advance_sequence(&kind, sequence) {
            event["sequence_number"] = json!(next);
        }
        if kind == "error" {
            tracker.failed = true;
            return self.forward_error(event).await;
        }
        match kind.as_str() {
            "response.created" => {
                if let Some(timing) = &self.state.timing {
                    timing.attach(&mut event);
                }
                if let Some(id) = event.pointer("/response/id").and_then(Value::as_str) {
                    self.adopt_public_id(id);
                }
                if let Some(response) = event.get("response") {
                    tracker.created =
                        save_ws_snapshot(serde_json::to_vec(response).expect("response JSON")).ok();
                    if tracker.created.is_none() {
                        return self.limit_failure(tracker).await;
                    }
                    tracker.saw_created = true;
                }
            }
            "response.output_item.done" => {
                if let Some(flow) = self.record_output_item_done(&event, tracker).await {
                    return flow;
                }
            }
            "response.completed"
            | "response.incomplete"
            | "response.cancelled"
            | "response.failed" => self.record_terminal_event(&kind, &mut event, tracker),
            _ => {}
        }
        if self.conn.send(&self.key, event).await {
            BridgeFlow::Continue
        } else {
            BridgeFlow::Disconnected
        }
    }

    /// WS12c: an upstream close replaces the error. A nested `error` object is
    /// already the native frame, so its members (`status`, `headers`, extras)
    /// pass unchanged; a flat SSE error becomes the WebSocket error shape.
    async fn forward_error(&self, event: Value) -> BridgeFlow {
        if mirror_upstream_close(&self.conn, &self.state) {
            return BridgeFlow::Continue;
        }
        let sent = if event.get("error").is_some_and(Value::is_object) {
            self.conn.send(&self.key, event).await
        } else {
            let error = WsError::from_error_value(&event, None, None);
            self.conn.send_error(&self.key, error).await
        };
        if sent {
            BridgeFlow::Continue
        } else {
            BridgeFlow::Disconnected
        }
    }

    /// WS12a local interruption for upstreams without native interruption.
    async fn emulate_interrupt(
        &self,
        mut body: axum::body::BodyDataStream,
        tracker: BridgeTracker,
    ) -> TurnOutcome {
        let Ok(mut response) = tracker
            .created
            .expect("interrupt after created")
            .load::<Value>()
            .await
        else {
            let _ = self
                .conn
                .send_error(&self.key, WsError::parser_limit())
                .await;
            return TurnOutcome::default();
        };
        let mut output = Vec::with_capacity(tracker.done_items.len());
        for saved in tracker.done_items.into_values() {
            let Ok(item) = saved.load::<Value>().await else {
                let _ = self
                    .conn
                    .send_error(&self.key, WsError::parser_limit())
                    .await;
                return TurnOutcome::default();
            };
            output.push(item);
        }
        response["status"] = json!("completed");
        response["completed_at"] = json!(jiff::Timestamp::now().as_second());
        response["usage"] = Value::Null;
        let retained = TerminalOutput::new(&output);
        response["output"] = Value::Array(output);
        let sequence = tracker.next_sequence.unwrap_or(0);
        let appendable = self.conn.is_v1() && self.retainable(&retained);
        let accepted = json!({
            "type": "response.interrupt.accepted",
            "response_id": self.public_id,
            "sequence_number": sequence,
        });
        let completed = json!({
            "type": if appendable { "response.done" } else { "response.completed" },
            "sequence_number": sequence + 1,
            "response": response,
        });
        let delivered =
            self.conn.send(&self.key, accepted).await && self.conn.send(&self.key, completed).await;
        // L2.1: the pipeline keeps settling usage and the request log.
        tokio::spawn(async move { while body.next().await.is_some() {} });
        TurnOutcome {
            status: Some("completed".to_string()),
            output: retained,
            appendable,
            disconnected: !delivered,
            next_sequence: Some(sequence + 2),
            public_id: None,
        }
    }
}

// Search only the newly received suffix. A frame split into n chunks is
// scanned once; many frames in one chunk cause at most one buffer move.
fn frame_end(buffer: &[u8], scan: &mut usize) -> Option<usize> {
    for at in memchr::memchr_iter(b'\n', &buffer[*scan..]) {
        let end = *scan + at + 1;
        if buffer[..end].ends_with(b"\n\n") || buffer[..end].ends_with(b"\n\r\n") {
            *scan = end;
            return Some(end);
        }
    }
    *scan = buffer.len();
    None
}

fn parse_sse_data_frame(frame: &[u8]) -> Option<std::borrow::Cow<'_, str>> {
    use std::borrow::Cow;
    let mut lines = std::str::from_utf8(frame)
        .ok()?
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .map(|line| line.strip_prefix(' ').unwrap_or(line));
    let first = lines.next()?;
    let mut data = Cow::Borrowed(first);
    for line in lines {
        data.to_mut().push('\n');
        data.to_mut().push_str(line);
    }
    Some(data)
}
