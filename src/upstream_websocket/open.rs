use super::*;
use serde::ser::SerializeMap;
use tokio::time::Instant;

#[derive(Clone)]
pub(crate) struct UpstreamWsTarget {
    pub(crate) pool: Arc<WsPool>,
    pub(crate) options: ResponsesOptions,
    pub(crate) identity: Option<history::Digest>,
    pub(crate) provider_id: String,
    pub(crate) base_url: String,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) proxy: Option<String>,
    pub(crate) timeout_ms: u64,
    pub(crate) channel_id: String,
    pub(crate) upstream_model: String,
}

pub(crate) enum TurnOpenError {
    Cold(Value),
    /// WS2c: no `101`; the untouched encoded body is returned for HTTP fallback.
    Handshake {
        error: HandshakeError,
        body: Value,
    },
    Send(String),
}

pub(crate) struct ResponsesWsTurnSource {
    pub(super) slot: OwnedMutexGuard<ResponsesWsSlot>,
    pub(super) session: Option<Box<dyn ResponsesWsSession>>,
    pub(super) target: UpstreamWsTarget,
    pub(super) payload: Option<Value>,
    pub(super) basis: Option<history::Basis>,
    pub(super) sent_at: Instant,
    pub(super) incremental: bool,
    pub(super) multiplexed: bool,
    pub(super) spool_bytes: usize,
}

impl UpstreamWsTarget {
    fn scope(&mut self, auth: &crate::auth::AuthResult) -> pool::Scope {
        let principal = (
            &auth.tenant_id,
            &auth.user_id,
            &auth.api_key_id,
            auth.internal_source.map(|s| s.request_kind()),
        );
        if self.options.pooled()
            && self.options.multiplex != Some(true)
            && let Some(id) = self.identity
            && !self.headers.iter().any(|(k, _)| {
                ["session_id", "session-id", "thread-id"]
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(k))
            })
        {
            let hash = history::digest(&(&principal, id));
            let session = uuid::Uuid::from_bytes(hash[..16].try_into().unwrap());
            self.headers
                .push(("session_id".into(), session.to_string()));
        }
        // Fingerprint the effective route, not the global routing revision:
        // persisting a successful Upgrade increments that revision itself.
        let route = history::digest(&(
            principal,
            &self.provider_id,
            &self.channel_id,
            &self.base_url,
            &self.upstream_model,
            &self.headers,
            &self.proxy,
            self.options,
            self.timeout_ms,
        ));
        pool::Scope {
            route,
            identity: self.identity,
        }
    }
}

pub(super) async fn connect_with_turn_state(
    target: &UpstreamWsTarget,
    turn_state: Option<&str>,
) -> Result<Box<dyn ResponsesWsSession>, HandshakeError> {
    let mut headers = target.headers.clone();
    if let Some(turn_state) = turn_state {
        headers.retain(|(name, _)| !name.eq_ignore_ascii_case(TURN_STATE_HEADER));
        headers.push((TURN_STATE_HEADER.to_string(), turn_state.to_string()));
    }
    let start = Instant::now();
    let result = connect_responses_websocket(
        &target.base_url,
        &headers,
        target.proxy.as_deref(),
        target.timeout_ms,
    )
    .await;
    metrics::histogram!("monoize_responses_ws_handshake_seconds")
        .record(start.elapsed().as_secs_f64());
    result
}

/// WS2h items 1–2 and WS18: obtains the lane session for this attempt and sends
/// the create frame (none for a successor).
pub(crate) async fn open_turn_source(
    turn: &ResponsesWsTurn,
    mut target: UpstreamWsTarget,
    body: Value,
    history: Option<History>,
    auth: &crate::auth::AuthResult,
    capture: Option<&mut Option<Value>>,
    spool_bytes: usize,
) -> Result<ResponsesWsTurnSource, TurnOpenError> {
    let scope = target.scope(auth);
    let options = target.options;
    let pooled = options.pooled();
    let basis = history.as_ref().map(|h| h.basis.clone());
    let mut slot = turn.lane.lock_slot().await;
    if channel_rejects_steering(&target.channel_id) {
        turn.state.steer_rejected.store(true, Ordering::Release);
    }
    let same_route = slot.session.is_some()
        && slot.route == Some(scope.route)
        && slot
            .lease
            .as_ref()
            .is_none_or(|lease| lease.scope.identity == scope.identity)
        && slot.channel_id == target.channel_id
        && slot.upstream_model == target.upstream_model;
    if turn.successor.is_some() {
        if let Some(capture) = capture {
            *capture = Some(body.clone());
        }
        if !same_route || slot.stashed.is_empty() {
            return Err(TurnOpenError::Send(
                "the steering successor session is unavailable".to_string(),
            ));
        }
        let session = slot.session.take();
        return Ok(ResponsesWsTurnSource {
            multiplexed: slot.lease.as_ref().is_some_and(|l| l.stream.is_some()),
            slot,
            session,
            target,
            payload: Some(body),
            basis,
            sent_at: Instant::now(),
            incremental: false,
            spool_bytes,
        });
    }
    if body.get("previous_response_id") == Some(&Value::Null)
        || slot.route != Some(scope.route)
        || slot
            .lease
            .as_ref()
            .is_some_and(|lease| lease.scope.identity != scope.identity)
    {
        slot.turn_state = None;
        slot.route = Some(scope.route);
    }
    // A stashed successor belongs to its WS18 turn only; an ordinary turn must
    // never read its frames, so that session is replaced.
    let mut parent = None;
    let mut path = "pinned";
    let mut session = if same_route && slot.stashed.is_empty() {
        slot.session.take()
    } else {
        if let Some(mut held) = slot.session.take() {
            held.close().await;
        }
        slot.forget_session_state();
        if pooled && slot.turn_state.is_none() {
            let candidate = target
                .pool
                .checkout(
                    scope,
                    options,
                    history.as_ref(),
                    turn.previous_response_id.as_deref(),
                )
                .await;
            if turn.detached || candidate.is_some() {
                target.pool.replenish(&target, scope);
            }
            candidate.map(|mut c| {
                parent = c.parent;
                if parent.is_some() {
                    slot.turn_state = c.lease.turn_state.take();
                }
                path = c.path;
                slot.lease = Some(c.lease);
                c.socket
            })
        } else {
            None
        }
    };
    if session.is_none() && turn.detached {
        metrics::counter!("monoize_responses_transport_total", "path" => "http_miss").increment(1);
        return Err(TurnOpenError::Cold(body));
    }
    let mut delta = None;
    if session.is_some() && !turn.warmup && options.continuation != Some(false) {
        if let Some((anchor, offset)) = parent {
            delta = Some((anchor.id.clone(), offset));
        } else if path == "pinned" {
            delta = explicit_offset(&slot, turn, &body, history.as_ref())
                .and_then(|offset| Some((slot.last_upstream_id.clone()?, offset)));
            if delta.is_none()
                && options.auto_prefix
                && turn.previous_response_id.is_none()
                && slot.pending_steer_parts == 0
                && let Some(h) = &history
                && let Some(a) = slot.lease.as_ref().and_then(|l| l.anchor.as_ref())
                && let Some(offset) = h.tail(&a.tip)
            {
                delta = Some((a.id.clone(), offset));
            }
        }
    }
    // A large transcript may have a tiny wire suffix. Size only the part
    // selected for materialization, before taking ownership of the HTTP body.
    if spool_bytes > 0 {
        let limit = message_max_bytes();
        let too_large = match &delta {
            Some((id, offset)) => {
                let selected = body
                    .as_object()
                    .unwrap()
                    .iter()
                    .map(|(key, value)| {
                        if key == "input" {
                            value.as_array().unwrap()[*offset..]
                                .iter()
                                .map(crate::payload::ws_spool_bytes)
                                .fold(0usize, usize::saturating_add)
                        } else {
                            crate::payload::ws_spool_bytes(value)
                        }
                    })
                    .fold(0usize, usize::saturating_add);
                selected > limit
                    || selected.saturating_add(incremental_create(&body, id, *offset).len()) > limit
            }
            None => exceeds_limit(&body, spool_bytes),
        };
        if too_large {
            slot.forget_session_state();
            return Err(TurnOpenError::Cold(body));
        }
    }
    // A full request contains pending steering. The original socket would
    // prepend it a second time, so replace it before writing any data.
    if delta.is_none() && slot.pending_steer_parts != 0 {
        if let Some(mut held) = session.take() {
            held.close().await;
        }
        slot.forget_session_state();
    }
    let mut session = match session {
        Some(session) => session,
        None => {
            path = "cold";
            let born = Instant::now();
            let permit = pooled.then(|| target.pool.reserve(&target)).flatten();
            let socket = match connect_with_turn_state(&target, slot.turn_state.as_deref()).await {
                Ok(io) => io,
                Err(error) => return Err(TurnOpenError::Handshake { error, body }),
            };
            if let Some(permit) = permit {
                let c = target.pool.attach(
                    scope,
                    options.multiplex == Some(true) && slot.turn_state.is_none(),
                    socket,
                    permit,
                    born,
                    path,
                );
                slot.lease = Some(c.lease);
                target.pool.replenish(&target, scope);
                c.socket
            } else {
                socket
            }
        }
    };
    if path != "pinned"
        && let Some(state) = session.handshake_turn_state()
    {
        slot.turn_state = Some(state);
    }
    let multiplexed = slot.lease.as_ref().is_some_and(|l| l.stream.is_some());
    if let Some(lease) = &mut slot.lease {
        if let Some(stream) = &lease.stream {
            stream.begin(options.fork == Some(true) && delta.is_some());
        }
        lease.anchor = None;
        lease.reusable = false;
    }
    // An explicit continuation can fail the compatibility check even though
    // the client ID is valid. The downstream lane has reconstructed all input.
    let replay = turn.previous_response_id.is_some() && delta.is_none();
    if replay {
        slot.turn_state = None;
    }
    let mut payload = create_payload(&slot, turn, body);
    if replay && options.dialect == ResponsesDialect::Standard {
        payload["previous_response_id"] = Value::Null;
    }
    if let Some(obj) = payload.as_object_mut() {
        obj.remove("stream_id");
        if options.dialect == ResponsesDialect::Codex {
            obj.insert("store".into(), Value::Bool(false));
            obj.remove("stream_options");
        }
    }
    let incremental = delta.is_some();
    if let Some(capture) = capture {
        let mut sent = match &delta {
            Some((id, offset)) => {
                let mut fields = serde_json::Map::new();
                for (key, value) in payload.as_object().unwrap() {
                    let value = if key == "input" {
                        Value::Array(value.as_array().unwrap()[*offset..].to_vec())
                    } else {
                        value.clone()
                    };
                    fields.insert(key.clone(), value);
                }
                fields.insert("previous_response_id".into(), Value::String(id.clone()));
                Value::Object(fields)
            }
            None => payload.clone(),
        };
        if let Some(stream) = slot.lease.as_ref().and_then(|lease| lease.stream.as_ref()) {
            sent["stream_id"] = Value::String(stream.id().to_string());
        }
        *capture = Some(sent);
    }
    let (payload, text) = encode_create(payload, delta, spool_bytes)
        .await
        .map_err(TurnOpenError::Send)?;
    let bytes = text.len()
        + slot
            .lease
            .as_ref()
            .and_then(|lease| lease.stream.as_ref())
            .map_or(0, mux::Registration::tag_bytes);
    drop(history);
    let write_start = Instant::now();
    if let Err(error) = session.send_text(text).await {
        slot.forget_session_state();
        return Err(TurnOpenError::Send(error));
    }
    let sent_at = Instant::now();
    metrics::histogram!("monoize_responses_ws_send_seconds")
        .record(write_start.elapsed().as_secs_f64());
    metrics::counter!("monoize_responses_transport_total", "path" => path).increment(1);
    metrics::counter!("monoize_responses_ws_bytes_total", "input" => if incremental { "delta" } else { "full" }).increment(bytes as u64);
    tracing::debug!(
        path,
        incremental,
        bytes,
        multiplexed,
        "sent Responses create"
    );
    let retain = incremental || multiplexed;
    Ok(ResponsesWsTurnSource {
        slot,
        session: Some(session),
        target,
        payload: retain.then_some(payload),
        basis,
        sent_at,
        incremental,
        multiplexed,
        spool_bytes,
    })
}

/// The `response.create` payload of an ordinary turn (WS2h).
fn create_payload(slot: &ResponsesWsSlot, turn: &ResponsesWsTurn, body: Value) -> Value {
    let mut payload = responses_ws_create_payload(body);
    if let Some(object) = payload.as_object_mut() {
        if turn.warmup {
            object.insert("generate".to_string(), Value::Bool(false));
        }
        if !object.contains_key("client_metadata")
            && let Some(metadata) = turn.client_metadata.clone()
        {
            object.insert("client_metadata".to_string(), metadata);
        }
        if let Some(turn_state) = slot.turn_state.clone() {
            let metadata = object
                .entry("client_metadata")
                .or_insert_with(|| Value::Object(serde_json::Map::new()));
            if let Some(metadata) = metadata.as_object_mut()
                && !metadata.contains_key(TURN_STATE_HEADER)
            {
                metadata.insert(TURN_STATE_HEADER.to_string(), Value::String(turn_state));
            }
        }
    }
    payload
}

fn content_parts(content: &Value) -> usize {
    content.as_array().map_or(1, Vec::len)
}

/// WS2h item 2: content parts a steer input contributes to the encoded history.
pub(super) fn steer_content_parts(input: &Value) -> usize {
    match input {
        Value::Array(items) => items
            .iter()
            .map(|item| item.get("content").map_or(1, content_parts))
            .sum(),
        _ => 1,
    }
}

fn explicit_offset(
    slot: &ResponsesWsSlot,
    turn: &ResponsesWsTurn,
    payload: &Value,
    history: Option<&History>,
) -> Option<usize> {
    let full_input = payload.get("input")?.as_array()?;
    let previous = turn.previous_response_id.as_ref()?;
    if slot.last_public_id.as_ref() != Some(previous) {
        return None;
    }
    let basis = match slot.checkpoint.as_ref() {
        Some(checkpoint) if history?.continues(checkpoint) => checkpoint.input.len,
        _ => return None,
    };
    let replayed = basis.saturating_add(slot.last_output.len());
    if full_input.len() < replayed {
        return None;
    }
    // The replayed previous output must be exactly the upstream's own output
    // items, proven by item id; anything else needs the full create.
    for ((kind, id), item) in slot.last_output.iter().zip(&full_input[basis..replayed]) {
        let id = id.as_deref()?;
        let item_kind = item
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("message");
        if item_kind != kind || item.get("id").and_then(Value::as_str) != Some(id) {
            return None;
        }
    }
    // The encoder merges adjacent user messages, so pending steering must span
    // whole items by content part count; a merge with new input needs the full create.
    let mut prefix = replayed;
    let mut parts = 0;
    while parts < slot.pending_steer_parts {
        let item = full_input.get(prefix)?;
        if item.get("role").and_then(Value::as_str) != Some("user") {
            return None;
        }
        parts += item.get("content").map_or(1, content_parts);
        prefix += 1;
    }
    if parts != slot.pending_steer_parts {
        return None;
    }
    Some(prefix)
}

pub(super) fn exceeds_limit(body: &Value, spool_bytes: usize) -> bool {
    spool_bytes > 0
        && spool_bytes.saturating_add(crate::upstream::serialized_json_len(body))
            > message_max_bytes()
}

/// Disk reads run outside the async executor and only touch the selected suffix.
/// Keep the original marker-bearing body available for a definitive refusal.
pub(super) async fn encode_create(
    payload: Value,
    delta: Option<(String, usize)>,
    spool_bytes: usize,
) -> Result<(Value, String), String> {
    if spool_bytes == 0 {
        let text = match delta {
            Some((id, offset)) => incremental_create(&payload, &id, offset),
            None => payload.to_string(),
        };
        return Ok((payload, text));
    }
    let storage = crate::payload::current().ok_or("missing request payload storage")?;
    tokio::task::spawn_blocking(move || -> io::Result<_> {
        let mut out = Vec::with_capacity(if delta.is_some() {
            4096
        } else {
            spool_bytes + 4096
        });
        if let Some((id, offset)) = delta {
            out.extend_from_slice(b"{\"previous_response_id\":");
            serde_json::to_writer(&mut out, &id)?;
            for (key, value) in payload.as_object().unwrap() {
                out.push(b',');
                serde_json::to_writer(&mut out, key)?;
                out.push(b':');
                if key == "input" {
                    out.push(b'[');
                    for (i, item) in value.as_array().unwrap()[offset..].iter().enumerate() {
                        if i > 0 {
                            out.push(b',');
                        }
                        crate::payload::write_json(&mut out, item, Some(&storage))?;
                    }
                    out.push(b']');
                } else {
                    crate::payload::write_json(&mut out, value, Some(&storage))?;
                }
            }
            out.push(b'}');
        } else {
            crate::payload::write_json(&mut out, &payload, Some(&storage))?;
        }
        Ok((payload, String::from_utf8(out).map_err(io::Error::other)?))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

fn incremental_create(payload: &Value, parent: &str, offset: usize) -> String {
    let mut output = Vec::new();
    let mut serializer = serde_json::Serializer::new(&mut output);
    let mut object = serde::Serializer::serialize_map(&mut serializer, None).unwrap();
    for (key, value) in payload.as_object().unwrap() {
        if key == "input" {
            object
                .serialize_entry(key, &value.as_array().unwrap()[offset..])
                .unwrap();
        } else {
            object.serialize_entry(key, value).unwrap();
        }
    }
    object
        .serialize_entry("previous_response_id", parent)
        .unwrap();
    object.end().unwrap();
    String::from_utf8(output).expect("JSON is UTF-8")
}

/// WS2: synthetic warmup frames fed through the stream decoder when a warmup
/// turn cannot reach an upstream WebSocket (WS2c, WS6).
pub(crate) fn local_warmup_frames(model: &str) -> Vec<String> {
    let id = format!("resp_monoize_warmup_{}", uuid::Uuid::new_v4().simple());
    let created_at = chrono::Utc::now().timestamp();
    let response = |status: &str, usage: Value| {
        json!({
            "id": id,
            "object": "response",
            "created_at": created_at,
            "status": status,
            "model": model,
            "output": [],
            "usage": usage,
        })
    };
    vec![
        json!({
            "type": "response.created",
            "sequence_number": 0,
            "response": response("in_progress", Value::Null),
        })
        .to_string(),
        json!({
            "type": "response.completed",
            "sequence_number": 1,
            "response": response(
                "completed",
                json!({"input_tokens": 0, "output_tokens": 0, "total_tokens": 0}),
            ),
        })
        .to_string(),
    ]
}
