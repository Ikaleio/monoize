use super::*;

/// How a turn ended downstream.
#[derive(Default)]
pub(super) struct TurnOutcome {
    pub(super) status: Option<String>,
    pub(super) output: Vec<Value>,
    pub(super) appendable: bool,
    pub(super) disconnected: bool,
    pub(super) next_sequence: Option<i64>,
}

pub(super) async fn run_turn(
    conn: &Arc<Connection>,
    key: &LaneKey,
    lane: &Arc<ResponsesWsLane>,
    mut prepared: PreparedTurn,
    relay: &mut mpsc::UnboundedReceiver<ResponsesWsRelay>,
    sequences: &mut HashMap<String, i64>,
) -> Option<FinishedTurn> {
    let public_id = format!("resp_monoize_{}", uuid::Uuid::new_v4().simple());
    let (control_tx, control_rx) = watch::channel(ResponsesWsControl::Running);
    let control_tx = Arc::new(control_tx);
    let (steer_tx, steer_rx) = mpsc::unbounded_channel();
    let state = Arc::new(ResponsesWsTurnState::default());
    if let Ok(mut active) = conn.active.lock() {
        active.insert(
            key.clone(),
            ActiveTurn {
                public_id: public_id.clone(),
                control: control_tx.clone(),
                steer: steer_tx,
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
    let pipeline = ResponsesWsTurn {
        detached: false,
        control: control_rx.clone(),
        steer: Arc::new(StdMutex::new(Some(steer_rx))),
        lane: lane.clone(),
        state: state.clone(),
        public_response_id: public_id.clone(),
        previous_response_id: prepared.previous.clone(),
        warmup: prepared.warmup,
        successor: prepared.successor.clone(),
        client_metadata: prepared.client_metadata.clone(),
        encrypted_include_added: prepared.strip_encrypted,
        connection_closed: conn.lifetime.subscribe(),
    };
    let turn = RegisteredTurn {
        conn,
        key,
        lane,
        public_id,
        state,
        input_bytes: serialized_len(&prepared.full_input),
    };

    let mut outcome = turn
        .dispatch(&mut prepared, pipeline, control_rx, relay, sequences)
        .await;
    if turn.state.local_warmup() && outcome.status.is_none() && !outcome.disconnected {
        outcome = send_local_warmup(conn, key, &turn.public_id, &prepared).await;
    }
    if let Some(sequence) = outcome.next_sequence {
        sequences.insert(turn.public_id.clone(), sequence);
    }
    if let Ok(mut active) = conn.active.lock()
        && active
            .get(key)
            .is_some_and(|entry| entry.public_id == turn.public_id)
    {
        active.remove(key);
    }
    drop(control_tx);
    let mut finished = turn.retain(prepared, outcome);
    if turn.state.upstream_kind() == UPSTREAM_KIND_WEBSOCKET {
        turn.drain_followups(&mut finished, relay, sequences).await;
    }
    // WS17: only a successor reads the finished turn; the cache entry holds the rest.
    if !lane.has_successor() {
        finished = None;
    }
    finished
}

/// A turn registered in `Connection::active`.
struct RegisteredTurn<'a> {
    conn: &'a Arc<Connection>,
    key: &'a LaneKey,
    lane: &'a Arc<ResponsesWsLane>,
    public_id: String,
    state: Arc<ResponsesWsTurnState>,
    input_bytes: usize,
}

impl RegisteredTurn<'_> {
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

        let bridge = TurnBridge {
            conn: conn.clone(),
            key: self.key.clone(),
            public_id: self.public_id.clone(),
            control,
            state: self.state.clone(),
            strip_encrypted: prepared.strip_encrypted,
            input_items: prepared.full_input.len(),
            oversized: prepared.oversized,
            input_bytes: self.input_bytes,
        };
        let input = prepared
            .request
            .remove("input")
            .expect("assembled WS input");
        let mut request = prepared.request.clone();
        request.insert("input".to_owned(), input);
        let result = crate::payload::scoped(
            Arc::default(),
            super::create_response_prefer_websocket(
                conn.state.clone(),
                headers,
                Value::Object(request),
                pipeline,
            ),
        )
        .await;
        match result {
            Err(err) => {
                let _ = conn.send_error(self.key, WsError::from_app(&err)).await;
                TurnOutcome::default()
            }
            Ok(response) if !response.status().is_success() => {
                let status = response.status().as_u16();
                let body = axum::body::to_bytes(response.into_body(), 1024 * 1024)
                    .await
                    .unwrap_or_default();
                let value = serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null);
                let _ = conn
                    .send_error(self.key, WsError::from_error_value(&value, Some(status)))
                    .await;
                TurnOutcome::default()
            }
            Ok(response) => bridge.run(response, relay, sequences).await,
        }
    }

    fn retain(&self, prepared: PreparedTurn, outcome: TurnOutcome) -> Option<FinishedTurn> {
        if outcome.disconnected {
            return None;
        }
        match outcome.status.as_deref() {
            Some("completed" | "incomplete" | "cancelled") => {
                let mut controls = prepared.request;
                controls.remove("input");
                controls.remove("stream");
                controls.remove("previous_response_id");
                let fits = !prepared.oversized
                    && self.conn.limits.fits(
                        prepared
                            .full_input
                            .len()
                            .saturating_add(outcome.output.len()),
                        self.input_bytes
                            .saturating_add(serialized_len(&outcome.output)),
                    );
                let full_input = Arc::new(if fits {
                    prepared.full_input
                } else {
                    Vec::new()
                });
                let output = Arc::new(if fits { outcome.output } else { Vec::new() });
                if fits {
                    self.conn.set_entry(CacheEntry {
                        lane: self.key.clone(),
                        public_id: self.public_id.clone(),
                        input: full_input.clone(),
                        output: output.clone(),
                        pending_steers: Vec::new(),
                        controls: controls.clone(),
                        strip_encrypted: prepared.strip_encrypted,
                        appendable: outcome.appendable,
                    });
                } else {
                    // WS17: forwarded normally but no longer continuable.
                    self.conn.remove_entry(self.key, None);
                }
                Some(FinishedTurn {
                    public_id: self.public_id.clone(),
                    controls,
                    full_input,
                    output,
                    pending_steers: Vec::new(),
                    strip_encrypted: prepared.strip_encrypted,
                    oversized: !fits,
                })
            }
            _ => {
                if prepared.same_lane_previous
                    && let Some(previous) = prepared.previous.as_deref()
                {
                    self.conn.remove_entry(self.key, Some(previous));
                }
                None
            }
        }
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
                        forward_relay(self.conn, self.key, value.value, sequences).await;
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
            let fits = self.conn.limits.fits(
                finished
                    .full_input
                    .len()
                    .saturating_add(finished.output.len())
                    .saturating_add(pending.len()),
                self.input_bytes
                    .saturating_add(serialized_len(finished.output.as_ref()))
                    .saturating_add(serialized_len(&pending)),
            );
            if fits {
                self.conn
                    .set_pending_steers(self.key, &self.public_id, &pending);
                finished.pending_steers = pending;
            } else {
                self.conn.remove_entry(self.key, None);
                finished.full_input = Arc::default();
                finished.output = Arc::default();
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
    let created_at = chrono::Utc::now().timestamp();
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
        output: Vec::new(),
        appendable,
        disconnected: false,
        next_sequence: Some(2),
    }
}
