use super::*;
use crate::urp_spine::EncodedItems;

/// How a turn ended downstream.
#[derive(Default)]
pub(super) struct TurnOutcome {
    pub(super) status: Option<String>,
    pub(super) output: TerminalOutput,
    pub(super) appendable: bool,
    pub(super) disconnected: bool,
    pub(super) next_sequence: Option<i64>,
    /// The public id the bridge reported: the upstream `response.id` when
    /// `response.created` carried one, else the turn's internal handle.
    pub(super) public_id: Option<String>,
}

/// An upstream close replaces the error a failed turn would report.
pub(super) fn mirror_upstream_close(conn: &Connection, state: &ResponsesWsTurnState) -> bool {
    match state.take_upstream_close() {
        Some(frame) => {
            conn.close_with(frame);
            true
        }
        None => false,
    }
}

// Snapshot the terminal once. The same bytes drive limits, appendability and
// history storage.
#[derive(Default)]
pub(super) struct TerminalOutput {
    items: EncodedItems,
    literal: bool,
    file_ids: Vec<String>,
}

impl TerminalOutput {
    pub(super) fn new(output: &[Value]) -> Self {
        if output.is_empty() {
            return Self::default();
        }
        let mut file_ids = Vec::new();
        for item in output {
            collect_file_ids(item, &mut file_ids);
        }
        Self {
            items: EncodedItems::new(output),
            literal: output.iter().any(crate::payload::contains_spool_marker),
            file_ids,
        }
    }

    pub(super) fn fits(
        &self,
        limits: &ResponsesWebsocketLimits,
        items: usize,
        bytes: usize,
    ) -> bool {
        limits.fits(
            items.saturating_add(self.items.count()),
            bytes.saturating_add(self.items.len()),
        )
    }

    async fn append(self, history: &mut ItemHistory) -> Result<(), WsError> {
        history.prepare_external(self.literal).await?;
        history.push(self.items)
    }
}

pub(super) async fn run_turn(
    conn: &Arc<Connection>,
    key: &LaneKey,
    lane: &Arc<ResponsesWsLane>,
    mut prepared: PreparedTurn,
    relay: &mut mpsc::UnboundedReceiver<ResponsesWsRelay>,
    sequences: &mut HashMap<String, i64>,
) -> Option<FinishedTurn> {
    // Public only when the upstream reports no `response.id` of its own.
    let handle = format!("resp_monoize_{}", uuid::Uuid::new_v4().simple());
    let TurnHandles {
        control_tx,
        control_rx,
        steer_rx,
        credits,
        state,
    } = register_turn(conn, key, &handle, prepared.previous.clone())?;
    let pipeline = ResponsesWsTurn {
        detached: false,
        principal: conn.principal,
        connection_id: conn.connection_id,
        body_session: prepared.session,
        control: control_rx.clone(),
        steer: Arc::new(StdMutex::new(Some(steer_rx))),
        lane: lane.clone(),
        state: state.clone(),
        public_response_id: handle.clone(),
        previous_response_id: prepared.previous.clone(),
        external_parent: prepared.history.external_parent.clone(),
        file_scopes: prepared.history.file_scopes.clone(),
        warmup: prepared.warmup,
        explicit_generate: prepared.flags.generate,
        explicit_stream_false: prepared.flags.stream_false,
        explicit_background: prepared.flags.background,
        successor: prepared.successor.clone(),
        client_metadata: prepared.client_metadata.take(),
        encrypted_include_added: prepared.encrypted_include_added,
        connection_closed: conn.lifetime.subscribe(),
        force_named: conn.responses_ws_mode == ResponsesWsMode::ForceNamed,
        downstream_stream_id: key.clone(),
        preserve_connection: Some(conn.preserve_connection.clone()),
    };
    let checkpoint = !prepared.warmup
        && prepared
            .request
            .get("input")
            .and_then(Value::as_array)
            .and_then(|input| input.last())
            .is_some_and(urp::codec::responses::compaction_trigger);
    let mut turn = RegisteredTurn {
        conn,
        key,
        lane,
        public_id: handle,
        state,
        checkpoint,
        input_bytes: if checkpoint {
            0
        } else {
            prepared.history.logical_bytes()
        },
    };

    let mut outcome = turn
        .dispatch(&mut prepared, pipeline, control_rx, relay, sequences)
        .await;
    if turn.state.local_warmup()
        && outcome.status.is_none()
        && !outcome.disconnected
        && let Some(warmup) = turn.answer_warmup(&mut prepared).await
    {
        outcome = warmup;
    }
    if let Some(public_id) = outcome.public_id.take() {
        turn.public_id = public_id;
    }
    if let Some(sequence) = outcome.next_sequence {
        if sequences.len() >= 64 {
            sequences.clear();
        }
        sequences.insert(turn.public_id.clone(), sequence);
    }
    if let Ok(mut active) = conn.active.lock()
        && active
            .get(key)
            .is_some_and(|entry| Arc::ptr_eq(&entry.state, &turn.state))
    {
        active.remove(key);
    }
    drop(control_tx);
    let mut finished = turn.retain(prepared, outcome).await;
    if turn.state.upstream_kind() == UPSTREAM_KIND_WEBSOCKET {
        turn.drain_followups(&mut finished, relay, sequences).await;
        if finished.is_none() {
            lane.forget_continuation().await;
        }
    }
    if let Ok(mut pending) = conn.publishing.lock() {
        pending.remove(&turn.public_id);
    }
    drop(credits);
    // WS17: only a successor reads the finished turn; the cache entry holds the rest.
    if !lane.has_successor() {
        finished = None;
    }
    finished
}

/// Controls and state of a turn registered in `Connection::active`.
struct TurnHandles {
    control_tx: Arc<watch::Sender<ResponsesWsControl>>,
    control_rx: watch::Receiver<ResponsesWsControl>,
    steer_rx: mpsc::Receiver<Value>,
    credits: Arc<StdMutex<Vec<crate::upstream_websocket::ByteCharge>>>,
    state: Arc<ResponsesWsTurnState>,
}

/// Registers the turn under its internal handle; `None` once the connection closed.
fn register_turn(
    conn: &Connection,
    key: &LaneKey,
    handle: &str,
    previous_id: Option<String>,
) -> Option<TurnHandles> {
    let (control_tx, control_rx) = watch::channel(ResponsesWsControl::Running);
    let control_tx = Arc::new(control_tx);
    let (steer_tx, steer_rx) = mpsc::channel(8);
    let credits = Arc::default();
    let state = Arc::new(ResponsesWsTurnState::for_downstream(&conn.headers));
    if let Ok(mut active) = conn.active.lock() {
        active.insert(
            key.clone(),
            ActiveTurn {
                public_id: handle.to_owned(),
                previous_id,
                control: control_tx.clone(),
                steer: SteerSender {
                    tx: steer_tx,
                    credits: Arc::clone(&credits),
                },
                state: state.clone(),
            },
        );
    }
    // The reader sets `closed` before signalling registered turns, so a turn
    // registered after that signal observes `closed` here.
    if conn.is_closed() {
        if let Ok(mut active) = conn.active.lock() {
            active.remove(key);
        }
        return None;
    }
    Some(TurnHandles {
        control_tx,
        control_rx,
        steer_rx,
        credits,
        state,
    })
}

/// A turn registered in `Connection::active`.
struct RegisteredTurn<'a> {
    conn: &'a Arc<Connection>,
    key: &'a LaneKey,
    lane: &'a Arc<ResponsesWsLane>,
    public_id: String,
    state: Arc<ResponsesWsTurnState>,
    checkpoint: bool,
    input_bytes: usize,
}

/// A literal turn holds every text in memory. The decoders can add files to its scope, and nothing
/// that the client wrote may refer to them.
async fn spool_literals(
    mut request: Value,
    payload: Arc<crate::payload::Payload>,
) -> Result<Value, WsError> {
    tokio::task::spawn_blocking(move || {
        crate::payload::spool_strings(std::slice::from_mut(&mut request), &payload).map(|_| request)
    })
    .await
    .map_err(|_| WsError::history_limit())?
    .map_err(|_| WsError::history_limit())
}

impl RegisteredTurn<'_> {
    fn reset_checkpoint(&self, prepared: &mut PreparedTurn) {
        // Drop the trigger, old transcript and decoded prefix. An append may still need the
        // controls of this turn, including instructions whose text is on disk.
        let old = std::mem::take(&mut prepared.history);
        prepared.history.literal = old.literal;
        if old.controls_have_spools {
            for (key, value) in &prepared.request {
                if key != "input" {
                    prepared
                        .history
                        .payload
                        .inherit_referenced(&old.payload, value);
                }
            }
            prepared.history.controls_have_spools = true;
        }
        prepared.decoded_history = None;
        prepared.incoming_file_ids.clear();
    }

    async fn dispatch(
        &self,
        prepared: &mut PreparedTurn,
        pipeline: ResponsesWsTurn,
        control: watch::Receiver<ResponsesWsControl>,
        relay: &mut mpsc::UnboundedReceiver<ResponsesWsRelay>,
        sequences: &mut HashMap<String, i64>,
    ) -> TurnOutcome {
        let conn = self.conn;
        // WS11: every turn has its own request id; the upgrade id only correlates.
        let request_id = uuid::Uuid::new_v4().to_string();
        let mut headers = conn.headers.clone();
        if let Ok(value) = axum::http::HeaderValue::from_str(&request_id) {
            headers.insert("x-request-id", value);
        }
        tracing::debug!(
            connection_request_id = %conn.connection_request_id,
            request_id = %request_id,
            public_response_id = %self.public_id,
            "Responses WebSocket turn"
        );

        let payload = Arc::new(crate::payload::Payload::default());
        payload.inherit(&prepared.history.payload);
        if self.checkpoint {
            self.reset_checkpoint(prepared);
        }
        let bridge = TurnBridge {
            conn: conn.clone(),
            limits: ResponsesWebsocketLimits::current(),
            key: self.key.clone(),
            public_id: self.public_id.clone(),
            control,
            state: self.state.clone(),
            input_items: prepared.history.items,
            oversized: prepared.oversized,
            input_bytes: self.input_bytes,
        };
        let mut request = Value::Object(std::mem::take(&mut prepared.request));
        let ws_prefix = prepared.ws_prefix.take();
        if prepared.history.literal {
            request = match spool_literals(request, payload.clone()).await {
                Ok(request) => request,
                Err(error) => {
                    let _ = conn.send_error(self.key, error).await;
                    return TurnOutcome::default();
                }
            };
        }
        let answered = crate::capture::watching(
            conn.state.capture.is_some(),
            super::create_response_prefer_websocket(
                conn.state.clone(),
                headers,
                request,
                pipeline,
                ws_prefix,
            ),
        );
        let mut closed = conn.lifetime.subscribe();
        let (result, capture) = tokio::select! {
            biased;
            answered = Box::pin(crate::payload::scoped(payload, answered)) => answered,
            // The end of this wait tells the exchange that the client is gone, as it does for HTTP.
            // The exchange settles in a task of its own.
            _ = closed.wait_for(|closed| *closed) => {
                return TurnOutcome { disconnected: true, ..TurnOutcome::default() };
            }
        };
        let result = match (result, capture) {
            (Ok(response), Some(capture)) => Ok(capture.answer(response)),
            (Err(error), Some(capture)) => {
                capture.refused(&error);
                Err(error)
            }
            (result, None) => result,
        };
        match result {
            Err(err) => {
                if !mirror_upstream_close(conn, &self.state) {
                    let _ = conn.send_error(self.key, WsError::from_app(&err)).await;
                }
                TurnOutcome::default()
            }
            Ok(response) if !response.status().is_success() => {
                let status = response.status().as_u16();
                let headers = response_header_object(&response);
                let body = axum::body::to_bytes(response.into_body(), 1024 * 1024)
                    .await
                    .unwrap_or_default();
                let value = serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null);
                if !mirror_upstream_close(conn, &self.state) {
                    let error = WsError::from_error_value(&value, Some(status), headers);
                    let _ = conn.send_error(self.key, error).await;
                }
                TurnOutcome::default()
            }
            Ok(response) => bridge.run(response, relay, sequences).await,
        }
    }

    /// WS6: the local answer to a warmup no upstream WebSocket prepared.
    async fn answer_warmup(&self, prepared: &mut PreparedTurn) -> Option<TurnOutcome> {
        let mut controls = prepared
            .controls
            .load::<serde_json::Map<String, Value>>()
            .await
            .ok()?;
        if !prepared.history.payload.is_empty()
            && controls.values().any(crate::payload::contains_spool_marker)
            && let Ok(Value::Object(expanded)) = expand_json_with_payload(
                Value::Object(std::mem::take(&mut controls)),
                prepared.history.payload.clone(),
            )
            .await
        {
            controls = expanded;
        }
        prepared.request = controls;
        Some(send_local_warmup(self.conn, self.key, &self.public_id, prepared).await)
    }

    async fn retain(
        &self,
        prepared: PreparedTurn,
        mut outcome: TurnOutcome,
    ) -> Option<FinishedTurn> {
        if outcome.disconnected {
            return None;
        }
        if !matches!(
            outcome.status.as_deref(),
            Some("completed" | "incomplete" | "cancelled")
        ) {
            if prepared.same_lane_previous
                && let Some(previous) = prepared.previous.as_deref()
            {
                self.conn.remove_entry(self.key, previous, prepared.session);
            }
            return None;
        }
        let mut history = prepared.history;
        if !history.literal
            && let Some(slot) = prepared.decoded_history
            && let Ok(mut slot) = slot.lock()
            && let Some(decoded) = slot.take()
        {
            history.decoded = decoded;
        }
        let output_file_ids = std::mem::take(&mut outcome.output.file_ids);
        let mut files_bound = true;
        if !prepared.incoming_file_ids.is_empty() || !output_file_ids.is_empty() {
            files_bound = match self.state.file_scope() {
                Some(channel) => prepared
                    .incoming_file_ids
                    .into_iter()
                    .chain(output_file_ids)
                    .all(|id| bind_file(&mut history.file_scopes, id, &channel).is_ok()),
                None => self.state.local_warmup() && output_file_ids.is_empty(),
            };
        }
        let fits = files_bound
            && !prepared.oversized
            && outcome.output.fits(
                &ResponsesWebsocketLimits::current(),
                history.items,
                self.input_bytes,
            )
            && outcome.output.append(&mut history).await.is_ok();
        if fits {
            history.decoded.keep(self.conn.lane_digest(self.key));
            self.conn.set_entry(CacheEntry {
                lane: self.key.clone(),
                public_id: self.public_id.clone(),
                parent_id: prepared.previous,
                session: prepared.session,
                history: history.clone(),
                controls: prepared.controls.clone(),
                encrypted_include_added: prepared.encrypted_include_added,
                appendable: outcome.appendable,
            });
        } else {
            // Never evict an unrelated user's cached entry on a recycled `stream_id`:
            // only clear `appendable` on this lane and remove `prev_id` when it
            // belonged to this same lane and session.
            self.conn.clear_lane_appendable(self.key);
            if prepared.same_lane_previous
                && let Some(previous) = prepared.previous.as_deref()
            {
                self.conn.remove_entry(self.key, previous, prepared.session);
            }
            history = ItemHistory::default();
        }
        Some(FinishedTurn {
            public_id: self.public_id.clone(),
            session: prepared.session,
            controls: prepared.controls,
            history,
            encrypted_include_added: prepared.encrypted_include_added,
            oversized: !fits,
        })
    }

    async fn drain_followups(
        &self,
        finished: &mut Option<FinishedTurn>,
        relay: &mut mpsc::UnboundedReceiver<ResponsesWsRelay>,
        sequences: &mut HashMap<String, i64>,
    ) {
        // WS2i: the feeder may still be reading steering follow-ups; their
        // acknowledgements continue this response's sequence.
        let feeders = self.state.wait_feeders();
        tokio::pin!(feeders);
        loop {
            tokio::select! {
                biased;
                value = relay.recv() => match value {
                    Some(value) => {
                        forward_relay(self.conn, self.key, value, sequences).await;
                    }
                    None => break,
                },
                () = &mut feeders => break,
            }
        }
        // WS7: steering left pending for required input belongs to the history
        // the next continuation replays.
        let pending: Vec<Value> = self
            .state
            .take_pending_steers()
            .into_iter()
            .flat_map(steer_items)
            .collect();
        if !pending.is_empty()
            && let Some(finished) = finished.as_mut()
            && !finished.oversized
        {
            let history = &mut finished.history;
            if ResponsesWebsocketLimits::current().fits(
                history.items + pending.len(),
                history.logical_bytes() + serialized_len(&pending),
            ) && history.extend_external(&pending).await.is_ok()
            {
                self.conn
                    .update_entry_history(&self.public_id, finished.session, history.clone());
            } else {
                self.conn.clear_lane_appendable(self.key);
                self.conn
                    .remove_entry(self.key, &self.public_id, finished.session);
                finished.history = ItemHistory::default();
                finished.oversized = true;
            }
        }
        // WS17: an evicted entry takes its encoded history with it.
        if finished.as_ref().is_some_and(|finished| finished.oversized) {
            self.lane.forget_continuation().await;
        }
    }
}

/// WS6: local warmup answer when no upstream WebSocket can prepare it.
async fn send_local_warmup(
    conn: &Connection,
    key: &LaneKey,
    public_id: &str,
    prepared: &PreparedTurn,
) -> TurnOutcome {
    let created_at = jiff::Timestamp::now().as_second();
    let mut response = Map::new();
    response.insert("id".to_string(), json!(public_id));
    response.insert("object".to_string(), json!("response"));
    response.insert("created_at".to_string(), json!(created_at));
    response.insert("status".to_string(), json!("in_progress"));
    response.insert("completed_at".to_string(), Value::Null);
    response.insert(
        "model".to_string(),
        prepared
            .request
            .get("model")
            .cloned()
            .unwrap_or(Value::Null),
    );
    response.insert("output".to_string(), json!([]));
    response.insert("error".to_string(), Value::Null);
    response.insert("incomplete_details".to_string(), Value::Null);
    response.insert("previous_response_id".to_string(), json!(prepared.previous));
    response.insert("usage".to_string(), Value::Null);
    for field in [
        "instructions",
        "tools",
        "tool_choice",
        "temperature",
        "top_p",
        "reasoning",
        "text",
        "max_output_tokens",
        "max_tool_calls",
        "parallel_tool_calls",
        "store",
        "metadata",
        "prompt_cache_key",
        "safety_identifier",
        "service_tier",
        "truncation",
        "include",
    ] {
        if let Some(value) = prepared.request.get(field) {
            response.insert(field.to_string(), value.clone());
        }
    }
    let created = json!({
        "type": "response.created",
        "sequence_number": 0,
        "response": Value::Object(response.clone()),
    });
    response.insert("status".to_string(), json!("completed"));
    response.insert("completed_at".to_string(), json!(created_at));
    let appendable = conn.is_v1();
    let completed = json!({
        "type": if appendable { "response.done" } else { "response.completed" },
        "sequence_number": 1,
        "response": Value::Object(response),
    });
    if !conn.send(key, created).await || !conn.send(key, completed).await {
        return TurnOutcome {
            disconnected: true,
            ..TurnOutcome::default()
        };
    }
    TurnOutcome {
        status: Some("completed".to_string()),
        output: TerminalOutput::default(),
        appendable,
        disconnected: false,
        next_sequence: Some(2),
        public_id: None,
    }
}
