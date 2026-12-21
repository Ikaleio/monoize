use super::*;

/// WS4b: the public response a relayed event belongs to.
pub(super) fn relay_response_id(value: &Value) -> Option<String> {
    value
        .pointer("/steer/previous_response_id")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| crate::upstream_websocket::find_response_id(value).map(str::to_string))
}

/// WS4b: an acknowledgement takes the next number of the response it names;
/// provider-control notifications keep their upstream fields.
pub(super) async fn forward_relay(
    conn: &Connection,
    key: &LaneKey,
    relay: ResponsesWsRelay,
    sequences: &mut HashMap<String, i64>,
) -> bool {
    if let Some(bytes) = relay.binary {
        return conn.send_binary(bytes).await;
    }
    let mut value = relay.value;
    let kind = value
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if (kind.starts_with("response.interrupt.") || kind.starts_with("response.steer."))
        && value.is_object()
    {
        let next = relay_response_id(&value).and_then(|id| sequences.get_mut(&id));
        match next {
            Some(next) => {
                value["sequence_number"] = json!(*next);
                *next += 1;
            }
            None => {
                if let Some(object) = value.as_object_mut() {
                    object.remove("sequence_number");
                }
            }
        }
    }
    conn.send(key, value).await
}

/// The input of one turn after WS8/WS10/WS18 assembly.
pub(super) struct PreparedTurn {
    pub(super) request: Map<String, Value>,
    pub(super) history: Transcript,
    pub(super) controls: Snapshot,
    pub(super) session: Option<crate::keyed_hash::Digest>,
    pub(super) previous: Option<String>,
    pub(super) same_lane_previous: bool,
    pub(super) incoming_media_keys: Vec<String>,
    pub(super) warmup: bool,
    pub(super) flags: CreateFlags,
    /// WS5a: Monoize added `reasoning.encrypted_content` to `include`.
    pub(super) encrypted_include_added: bool,
    pub(super) client_metadata: Option<Value>,
    pub(super) successor: Option<(String, String)>,
    // WS18 successors still need settlement when their history is too large.
    pub(super) oversized: bool,
    pub(super) ws_prefix: Option<WsUrpPrefix>,
    pub(super) ws_urp_updated: Option<UpdatedUrpSlot>,
}

/// `response.create` flags a Standard upstream judges itself; the pipeline
/// body always streams and never carries them.
#[derive(Clone, Copy, Default)]
pub(super) struct CreateFlags {
    pub(super) generate: bool,
    pub(super) stream_false: bool,
    pub(super) background: bool,
}

struct PrepareError {
    error: Box<WsError>,
    /// The rejected same-lane parent and its body session.
    evict: Option<(String, Option<crate::keyed_hash::Digest>)>,
}

impl From<WsError> for PrepareError {
    fn from(error: WsError) -> Self {
        Self {
            error: Box::new(error),
            evict: None,
        }
    }
}

/// A finished turn kept for a possible WS18 successor.
pub(super) struct FinishedTurn {
    pub(super) public_id: String,
    pub(super) controls: Snapshot,
    pub(super) history: Transcript,
    pub(super) session: Option<crate::keyed_hash::Digest>,
    pub(super) encrypted_include_added: bool,
    pub(super) oversized: bool,
}

pub(super) async fn run_lane(
    conn: Arc<Connection>,
    key: LaneKey,
    lane: Arc<ResponsesWsLane>,
    mut jobs: mpsc::Receiver<LaneJob>,
    mut relay: mpsc::UnboundedReceiver<ResponsesWsRelay>,
) {
    let mut last: Option<FinishedTurn> = None;
    // WS4b: next sequence number per public response of this lane.
    let mut sequences: HashMap<String, i64> = HashMap::new();
    loop {
        if conn.is_closed() || conn.is_draining() {
            break;
        }
        let successor = lane.take_successor();
        let job = match successor {
            Some(successor) => Err(successor),
            None => {
                let job = tokio::select! {
                    biased;
                    value = relay.recv() => {
                        if let Some(value) = value {
                            forward_relay(&conn, &key, value, &mut sequences).await;
                        }
                        continue;
                    }
                    job = jobs.recv() => job,
                };
                match job {
                    Some(job) => Ok(job),
                    None => break,
                }
            }
        };
        if conn.is_closed() || conn.is_draining() {
            break;
        }
        let Ok(permit) = conn.generating.clone().acquire_owned().await else {
            break;
        };
        // Queued turns may wait here past a downstream close or drain; they must not start.
        if conn.is_closed() || conn.is_draining() {
            break;
        }
        // A multiplexed connection can outlive many pressure cycles. Admit
        // new turns in lane order, leaving controls and active turns alone.
        let _turn = match &job {
            Ok(job) => match crate::resources::memory::admit_turn("ws_turn", job.bytes) {
                Some(charge) => Some(charge),
                None => {
                    let error = WsError::new(
                        503,
                        "server_overloaded",
                        "node is under memory pressure",
                        None,
                    );
                    let _ = conn.send_error(&key, error).await;
                    continue;
                }
            },
            Err(_) => None,
        };
        let prepared = match job {
            Ok(job) => Box::pin(prepare_job(&conn, &key, job)).await,
            Err(successor) => match last.take() {
                Some(steered) => Box::pin(prepare_successor(
                    &ResponsesWebsocketLimits::current(),
                    steered,
                    successor,
                ))
                .await
                .map_err(Into::into),
                None => {
                    // No steered turn to continue: drop the upstream successor
                    // instead of letting a later turn read its frames.
                    lane.close().await;
                    continue;
                }
            },
        };
        let prepared = match prepared {
            Ok(prepared) => prepared,
            Err(failure) => {
                if let Some((previous, session)) = failure.evict {
                    conn.remove_entry(&key, &previous, session);
                    lane.forget_continuation().await;
                }
                let _ = conn.send_error(&key, *failure.error).await;
                continue;
            }
        };
        // WS14/WS15: only started turns count toward the turn quota.
        if conn.accepted_turns.fetch_add(1, Ordering::AcqRel) + 1
            > ResponsesWebsocketLimits::current().max_turns
        {
            let _ = conn
                .send_error(&key, WsError::connection_limit("turn quota"))
                .await;
            conn.start_drain();
            break;
        }
        if conn.is_closed() || conn.is_draining() {
            break;
        }
        last = Box::pin(run_turn(
            &conn,
            &key,
            &lane,
            prepared,
            &mut relay,
            &mut sequences,
        ))
        .await;
        drop(permit);
    }
    lane.close().await;
}

fn input_items(input: Option<Value>) -> Result<Vec<Value>, WsError> {
    match input {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => Ok(items),
        Some(text @ Value::String(_)) => {
            let mut item = Map::new();
            item.insert("role".into(), Value::String("user".into()));
            item.insert("content".into(), text);
            Ok(vec![Value::Object(item)])
        }
        Some(object @ Value::Object(_)) => Ok(vec![object]),
        Some(_) => Err(WsError::invalid(
            "Responses input must be a string, object, or array",
        )),
    }
}

/// WS5: preserve the difference between omitted, null and empty selectors.
fn validate_include(request: &Map<String, Value>) -> Result<(), WsError> {
    match request.get("include") {
        None | Some(Value::Null) => Ok(()),
        Some(Value::Array(values)) if values.iter().all(Value::is_string) => Ok(()),
        Some(_) => Err(WsError::invalid_request(
            "include must be an array of strings",
            "include",
        )),
    }
}

/// WS5a: a stateless turn replays its transcript, so its reasoning must carry
/// ciphertext. A stored turn keeps upstream state and gets no default. The
/// client receives every `encrypted_content` the upstream returns.
fn ensure_encrypted_reasoning(request: &mut Map<String, Value>) -> bool {
    if request.get("store") != Some(&Value::Bool(false)) || request.contains_key("include") {
        return false;
    }
    request.insert("include".into(), json!(["reasoning.encrypted_content"]));
    true
}

async fn expand_value_with_payload(
    value: Value,
    payload: Arc<crate::payload::Payload>,
) -> Result<Value, WsError> {
    expand_json_with_payload(value, payload)
        .await
        .map_err(|_| WsError::history_limit())
}

async fn materialize_literal_turn(
    history: &mut Transcript,
    items: &[Value],
    incoming: &mut Vec<Value>,
    controls: &mut Map<String, Value>,
    incoming_payload: &mut Option<Arc<crate::payload::Payload>>,
) -> Result<(), WsError> {
    if !history.payload.is_empty() && controls.values().any(crate::payload::contains_spool_marker) {
        let prior_payload = history.payload.clone();
        let raw_controls = std::mem::take(controls);
        *controls =
            match expand_value_with_payload(Value::Object(raw_controls), prior_payload).await? {
                Value::Object(expanded) => expanded,
                _ => return Err(WsError::history_limit()),
            };
    }
    if history.external > 0 {
        *history = Transcript {
            resource_bindings: std::mem::take(&mut history.resource_bindings),
            parent_calls: history.parent_calls,
            external_parent: history.external_parent.take(),
            ..Transcript::default()
        };
        history.extend(items).await?;
    }
    let Some(storage) = incoming_payload.take() else {
        return Ok(());
    };
    let raw_incoming = std::mem::take(incoming);
    *incoming = match expand_value_with_payload(Value::Array(raw_incoming), storage.clone()).await?
    {
        Value::Array(expanded) => expanded,
        _ => return Err(WsError::history_limit()),
    };
    if controls.values().any(crate::payload::contains_spool_marker) {
        let raw_controls = std::mem::take(controls);
        *controls = match expand_value_with_payload(Value::Object(raw_controls), storage).await? {
            Value::Object(expanded) => expanded,
            _ => return Err(WsError::history_limit()),
        };
    }
    Ok(())
}

fn build_referenced_payload(
    prior_payload: &crate::payload::Payload,
    incoming_payload: Option<&crate::payload::Payload>,
    prior_items: &[Value],
    incoming: &[Value],
    controls: &Map<String, Value>,
) -> Arc<crate::payload::Payload> {
    let merged = Arc::new(crate::payload::Payload::default());
    if !prior_payload.is_empty() {
        for item in prior_items {
            merged.inherit_referenced(prior_payload, item);
        }
        for value in controls.values() {
            merged.inherit_referenced(prior_payload, value);
        }
    }
    if let Some(storage) = incoming_payload
        && !storage.is_empty()
    {
        for item in incoming {
            merged.inherit_referenced(storage, item);
        }
        for value in controls.values() {
            merged.inherit_referenced(storage, value);
        }
    }
    merged
}

pub(super) async fn measure_spooled_extra<'a>(
    payload: Arc<crate::payload::Payload>,
    values: impl Iterator<Item = &'a Value>,
) -> usize {
    if payload.is_empty() {
        return 0;
    }
    crate::payload::scoped(payload, async {
        values
            .map(|value| {
                if crate::payload::contains_spool_marker(value) {
                    crate::payload::expanded_json_len(value).saturating_sub(serialized_len(value))
                } else {
                    0
                }
            })
            .fold(0usize, usize::saturating_add)
    })
    .await
}

async fn attach_spooled_payload(
    history: &mut Transcript,
    prior_items: &[Value],
    incoming: Vec<Value>,
    controls: &Map<String, Value>,
    incoming_payload: Option<Arc<crate::payload::Payload>>,
) -> Result<(Vec<Value>, usize), WsError> {
    if let Some(storage) = incoming_payload {
        history.payload = build_referenced_payload(
            &history.payload,
            Some(&storage),
            prior_items,
            &incoming,
            controls,
        );
        let saved = measure_spooled_extra(history.payload.clone(), incoming.iter()).await;
        let ctrl_saved = measure_spooled_extra(history.payload.clone(), controls.values()).await;
        history.external = history.external.saturating_add(saved);
        history.controls_have_spools = ctrl_saved > 0;
        return Ok((incoming, ctrl_saved));
    }
    if history.controls_have_spools && !history.payload.is_empty() {
        history.payload =
            build_referenced_payload(&history.payload, None, prior_items, &incoming, controls);
    }
    let items = if incoming.iter().any(large_text) {
        let parent = history.payload.clone();
        let (packed, storage, saved) =
            tokio::task::spawn_blocking(move || pack_user_text(incoming, parent))
                .await
                .map_err(|_| WsError::history_limit())?
                .map_err(|_| WsError::history_limit())?;
        history.payload = storage;
        history.external = history.external.saturating_add(saved);
        packed
    } else {
        incoming
    };
    let ctrl_saved = measure_spooled_extra(history.payload.clone(), controls.values()).await;
    history.controls_have_spools = ctrl_saved > 0;
    Ok((items, ctrl_saved))
}

type AssembledTurn = (
    Map<String, Value>,
    Transcript,
    Snapshot,
    Option<WsUrpPrefix>,
    Option<UpdatedUrpSlot>,
);

async fn assemble(
    limits: &ResponsesWebsocketLimits,
    mut controls: Map<String, Value>,
    mut history: Transcript,
    mut incoming: Vec<Value>,
    mut incoming_payload: Option<Arc<crate::payload::Payload>>,
    controls_from_cache: bool,
) -> Result<AssembledTurn, WsError> {
    if history.items.saturating_add(incoming.len()) > limits.history_max_items {
        return Err(WsError::history_limit());
    }
    // `incoming_payload.is_some()` only happens when `receive_text` verified
    // the raw frame contained zero literal `~monoize-spool:` markers before
    // streaming >64 KiB strings through `JsonInput`. Cached controls from a
    // prior turn legitimately contain spool markers backed by `history.payload`.
    let has_incoming_literal = incoming_payload.is_none()
        && (incoming.iter().any(crate::payload::contains_spool_marker)
            || (!controls_from_cache
                && controls.values().any(crate::payload::contains_spool_marker)));
    let literal = history.literal || has_incoming_literal;
    if !literal && incoming_payload.is_none() {
        match history
            .try_assemble_fast(limits, &mut controls, incoming)
            .await?
        {
            Ok((saved, prefix, slot)) => {
                return Ok((controls, history, saved, Some(prefix), Some(slot)));
            }
            Err(returned_incoming) => incoming = returned_incoming,
        }
    }
    let mut items = if literal {
        history.expanded().await?
    } else {
        history.load().await?
    };
    if literal {
        materialize_literal_turn(
            &mut history,
            &items,
            &mut incoming,
            &mut controls,
            &mut incoming_payload,
        )
        .await?;
    }
    history.literal = literal;
    let (incoming, controls_extra) = if !literal {
        attach_spooled_payload(&mut history, &items, incoming, &controls, incoming_payload).await?
    } else {
        (incoming, 0)
    };
    history.extend(&incoming).await?;
    if items.is_empty() {
        items = incoming;
    } else {
        items.extend(incoming);
    }
    let reset = controls.remove("previous_response_id") == Some(Value::Null);
    controls.remove("stream");
    let bytes = serde_json::to_vec(&controls).map_err(|_| WsError::history_limit())?;
    let fields = if controls.is_empty() {
        0
    } else {
        bytes.len() - 1
    };
    let size = fields
        + controls_extra
        + r#"{"stream":true,"input":}"#.len()
        + history.logical_bytes()
        + if reset {
            r#","previous_response_id":null"#.len()
        } else {
            0
        };
    if size > limits.history_max_bytes {
        return Err(WsError::history_limit());
    }
    let saved = save_ws_snapshot(bytes).map_err(|_| WsError::history_limit())?;
    if reset {
        controls.insert("previous_response_id".into(), Value::Null);
    }
    controls.insert("input".into(), Value::Array(items));
    controls.insert("stream".into(), Value::Bool(true));
    Ok((controls, history, saved, None, None))
}

async fn prepare_job(
    conn: &Connection,
    key: &LaneKey,
    job: LaneJob,
) -> Result<PreparedTurn, PrepareError> {
    let limits = &ResponsesWebsocketLimits::current();
    let (mut event, incoming_payload) = match job.body {
        QueuedBody::Ready(ready) => (ready.event, ready.payload),
        QueuedBody::Stored(snapshot, payload) => (
            snapshot
                .load()
                .await
                .map_err(|_| WsError::history_limit())?,
            payload,
        ),
    };
    if job.append {
        // WS10: legacy append continues the lane's appendable entry.
        if !event.contains_key("input") {
            return Err(WsError::invalid("response.append is missing input").into());
        }
        let mut incoming = input_items(event.remove("input"))?;
        let Some(entry) = conn.get_appendable_entry(key)? else {
            return Err(WsError::previous_response_not_found("<append>").into());
        };
        let previous = entry.public_id.clone();
        let evict = |error: WsError| PrepareError {
            error: Box::new(error),
            evict: Some((previous.clone(), entry.session)),
        };
        let mut history = entry.history.clone();
        conn.resolve_item_references(&mut incoming, entry.session, &mut history.resource_bindings)
            .await
            .map_err(evict)?;
        let mut incoming_media_keys = Vec::new();
        for item in &incoming {
            collect_media_resource_keys(item, &mut incoming_media_keys);
        }
        let mut controls: Map<String, Value> = entry
            .controls
            .load()
            .await
            .map_err(|_| evict(WsError::history_limit()))?;
        // A warmup entry never requested encrypted reasoning (WS5a).
        let encrypted_include_added =
            ensure_encrypted_reasoning(&mut controls) || entry.encrypted_include_added;
        let client_metadata = controls.get("client_metadata").cloned();
        let (request, history, controls, ws_prefix, ws_urp_updated) =
            assemble(limits, controls, history, incoming, incoming_payload, true)
                .await
                .map_err(evict)?;
        return Ok(PreparedTurn {
            request,
            history,
            controls,
            session: entry.session,
            previous: Some(previous),
            same_lane_previous: true,
            incoming_media_keys,
            warmup: false,
            flags: CreateFlags::default(),
            encrypted_include_added,
            client_metadata,
            successor: None,
            oversized: false,
            ws_prefix,
            ws_urp_updated,
        });
    }

    let previous = match event.remove("previous_response_id") {
        None => None,
        Some(Value::Null) => {
            event.insert("previous_response_id".into(), Value::Null);
            None
        }
        Some(Value::String(previous)) => Some(previous),
        Some(_) => {
            return Err(WsError::invalid_request(
                "previous_response_id must be a string",
                "previous_response_id",
            )
            .into());
        }
    };
    // Entries are keyed by body session because public ids are upstream ids.
    let session = crate::upstream_websocket::body_identity(&event);
    // WS7: any rejection of a same-lane continuation evicts the referenced entry.
    prepare_create(
        conn,
        key,
        event,
        previous.clone(),
        session,
        incoming_payload,
    )
    .await
    .map_err(|error| {
        let evict = previous.filter(|id| {
            error.code != "previous_response_not_found"
                && conn.entry_lane(id, Some(session)).as_ref() == Some(key)
        });
        PrepareError {
            error: Box::new(error),
            evict: evict.map(|id| (id, session)),
        }
    })
}

async fn prepare_create(
    conn: &Connection,
    key: &LaneKey,
    mut event: Map<String, Value>,
    previous: Option<String>,
    session: Option<crate::keyed_hash::Digest>,
    incoming_payload: Option<Arc<crate::payload::Payload>>,
) -> Result<PreparedTurn, WsError> {
    let limits = &ResponsesWebsocketLimits::current();
    if previous.is_some()
        && event
            .get("conversation")
            .is_some_and(|value| !value.is_null())
    {
        return Err(WsError::invalid_request(
            "conversation and previous_response_id are mutually exclusive",
            "previous_response_id",
        ));
    }
    event.remove("type");
    event.remove("stream_id");
    let generate = event.remove("generate");
    let warmup = matches!(generate, Some(Value::Bool(false)));
    validate_include(&event)?;
    // HTTP-only flags reach a Standard upstream, which rejects them on this
    // socket; the pipeline itself always streams.
    let background = event.get("background") == Some(&Value::Bool(true));
    if background {
        event.remove("background");
    }
    let flags = CreateFlags {
        generate: matches!(generate, Some(Value::Bool(true))),
        stream_false: event.get("stream") == Some(&Value::Bool(false)),
        background,
    };
    let mut incoming = input_items(event.remove("input"))?;
    if let Some(id) = previous.as_deref() {
        let barrier = conn
            .publishing
            .lock()
            .ok()
            .and_then(|pending| pending.get(id).map(watch::Sender::subscribe));
        if let Some(mut barrier) = barrier {
            let _ = barrier.changed().await;
        }
    }
    let (mut history, same_lane_previous) = match previous.as_deref() {
        Some(previous) => match conn.get_entry(previous, session)? {
            Some(entry) => (entry.history.clone(), entry.lane == *key),
            // Another connection or the upstream's own store may hold this
            // parent. Only the upstream can answer for it.
            None => (
                Transcript {
                    external_parent: Some(previous.to_owned()),
                    ..Transcript::default()
                },
                false,
            ),
        },
        None => (Transcript::default(), false),
    };
    conn.resolve_item_references(&mut incoming, session, &mut history.resource_bindings)
        .await?;
    let mut incoming_media_keys = Vec::new();
    for item in &incoming {
        collect_media_resource_keys(item, &mut incoming_media_keys);
    }
    let encrypted_include_added = !warmup && ensure_encrypted_reasoning(&mut event);
    let client_metadata = event.get("client_metadata").cloned();
    let (request, history, controls, ws_prefix, ws_urp_updated) =
        assemble(limits, event, history, incoming, incoming_payload, false).await?;
    Ok(PreparedTurn {
        request,
        history,
        controls,
        session,
        previous,
        same_lane_previous,
        incoming_media_keys,
        warmup,
        flags,
        encrypted_include_added,
        client_metadata,
        successor: None,
        oversized: false,
        ws_prefix,
        ws_urp_updated,
    })
}

/// WS18: steer input as Responses input items.
pub(super) fn steer_items(input: Value) -> Vec<Value> {
    match input {
        Value::String(text) => vec![json!({"role": "user", "content": text})],
        Value::Array(items) => items,
        other => vec![other],
    }
}

/// WS18: the request of an automatic steering successor. The upstream already
/// generates it, so history limits decide retention (WS17), never admission; an
/// oversized history is not materialized.
async fn prepare_successor(
    limits: &ResponsesWebsocketLimits,
    steered: FinishedTurn,
    successor: crate::upstream_websocket::ResponsesWsSuccessor,
) -> Result<PreparedTurn, WsError> {
    let steers: Vec<_> = successor
        .steer_inputs
        .into_iter()
        .flat_map(steer_items)
        .collect();
    let mut incoming_media_keys = Vec::new();
    for item in &steers {
        collect_media_resource_keys(item, &mut incoming_media_keys);
    }
    let mut history = steered.history;
    let mut oversized = steered.oversized
        || !limits.fits(
            history.items + steers.len(),
            history.logical_bytes() + serialized_len(&steers),
        );
    let mut request: Map<String, Value> = steered
        .controls
        .load()
        .await
        .map_err(|_| WsError::history_limit())?;
    let literal = steers.iter().any(crate::payload::contains_spool_marker);
    if !oversized
        && literal
        && !history.payload.is_empty()
        && request.values().any(crate::payload::contains_spool_marker)
    {
        let prior_payload = history.payload.clone();
        let raw_request = std::mem::take(&mut request);
        request = match expand_value_with_payload(Value::Object(raw_request), prior_payload).await?
        {
            Value::Object(expanded) => expanded,
            _ => return Err(WsError::history_limit()),
        };
    }
    let mut items = if oversized {
        Vec::new()
    } else if literal {
        history.expanded().await?
    } else {
        history.load().await?
    };
    if !oversized && history.extend_external(&steers).await.is_err() {
        oversized = true;
    }
    items.extend(steers);
    let client_metadata = request.get("client_metadata").cloned();
    request.insert("input".into(), Value::Array(items));
    request.insert("stream".into(), Value::Bool(true));
    Ok(PreparedTurn {
        request,
        history,
        controls: steered.controls,
        session: steered.session,
        previous: Some(steered.public_id),
        same_lane_previous: false,
        incoming_media_keys,
        warmup: false,
        flags: CreateFlags::default(),
        encrypted_include_added: steered.encrypted_include_added,
        client_metadata,
        successor: Some((successor.channel_id, successor.upstream_model)),
        oversized,
        ws_prefix: None,
        ws_urp_updated: None,
    })
}
