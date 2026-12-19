use super::*;
use serde::ser::SerializeMap;

/// Captures the few top-level fields stripped/mutated by `create_payload` so
/// pre-send fallbacks can restore the exact untouched HTTP body in O(1) with
/// zero deep cloning.
pub(super) struct SavedHttpFields {
    stream: Option<Value>,
    background: Option<Value>,
    generate: Option<Value>,
    previous_response_id: Option<Value>,
    kind: Option<Value>,
    store: Option<Value>,
    stream_options: Option<Value>,
    client_metadata: Option<Value>,
    turn_state_top: Option<Value>,
}

impl SavedHttpFields {
    pub(super) fn capture(body: &Value) -> Self {
        let obj = body.as_object();
        let get = |k: &str| obj.and_then(|o| o.get(k).cloned());
        Self {
            stream: get("stream"),
            background: get("background"),
            generate: get("generate"),
            previous_response_id: get("previous_response_id"),
            kind: get("type"),
            store: get("store"),
            stream_options: get("stream_options"),
            client_metadata: get("client_metadata"),
            turn_state_top: get(TURN_STATE_HEADER),
        }
    }

    pub(super) fn restore(self, mut payload: Value) -> Value {
        if let Some(obj) = payload.as_object_mut() {
            let mut set = |k: &str, v: Option<Value>| match v {
                Some(v) => {
                    obj.insert(k.to_string(), v);
                }
                None => {
                    obj.shift_remove(k);
                }
            };
            set("stream", self.stream);
            set("background", self.background);
            set("generate", self.generate);
            set("previous_response_id", self.previous_response_id);
            set("type", self.kind);
            set("store", self.store);
            set("stream_options", self.stream_options);
            set("client_metadata", self.client_metadata);
            set(TURN_STATE_HEADER, self.turn_state_top);
        }
        payload
    }
}

/// The `response.create` payload of an ordinary turn (WS2h).
pub(super) fn create_payload(
    slot: &ResponsesWsSlot,
    turn: &ResponsesWsTurn,
    body: Value,
    dialect: ResponsesDialect,
) -> Value {
    // Standard treats stream as HTTP-only; Codex carries it on the create itself.
    let stream =
        dialect == ResponsesDialect::Codex && body.get("stream") == Some(&Value::Bool(true));
    let mut payload = responses_ws_create_payload(body);
    if let Some(object) = payload.as_object_mut() {
        if stream {
            object.insert("stream".into(), Value::Bool(true));
        }
        // Standard creates carry the client's own non-default flags verbatim;
        // the upstream decides whether it accepts them.
        if dialect == ResponsesDialect::Standard {
            if turn.explicit_stream_false {
                object.insert("stream".into(), Value::Bool(false));
            }
            if turn.explicit_background {
                object.insert("background".into(), Value::Bool(true));
            }
        }
        if turn.warmup {
            object.insert("generate".to_string(), Value::Bool(false));
        } else if turn.explicit_generate {
            object.insert("generate".to_string(), Value::Bool(true));
        }
        if !object.contains_key("client_metadata")
            && let Some(metadata) = turn.client_metadata.clone()
        {
            object.insert("client_metadata".to_string(), metadata);
        }
        // The server owns transport tokens on pooled sockets. Client metadata
        // must not select another lane's opaque state on a shared physical
        // connection. A lane's own socket carries the client's token verbatim:
        // the client scopes it to one turn, so Monoize never adds a stale one.
        if slot.lease.is_some() {
            if let Some(metadata) = object
                .get_mut("client_metadata")
                .and_then(Value::as_object_mut)
            {
                metadata.retain(|name, _| !name.eq_ignore_ascii_case(TURN_STATE_HEADER));
            }
            object.shift_remove(TURN_STATE_HEADER);
            if let Some(turn_state) = slot.turn_state.clone() {
                let metadata = object
                    .entry("client_metadata")
                    .or_insert_with(|| Value::Object(serde_json::Map::new()));
                if let Some(metadata) = metadata.as_object_mut() {
                    metadata.insert(TURN_STATE_HEADER.to_string(), Value::String(turn_state));
                }
            }
        }
    }
    payload
}

/// Codex accepts only `reasoning_summary_delivery` inside `stream_options`.
pub(super) fn retain_codex_stream_options(object: &mut serde_json::Map<String, Value>) {
    let keep = match object.get_mut("stream_options") {
        Some(Value::Object(options)) => {
            options.retain(|name, _| name == "reasoning_summary_delivery");
            !options.is_empty()
        }
        _ => false,
    };
    if !keep {
        object.shift_remove("stream_options");
    }
}

pub(super) fn capture_sent_payload(
    payload: &Value,
    delta: Option<&(String, usize)>,
    stream_id: Option<&str>,
) -> Value {
    let mut sent = match delta {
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
    if let Some(id) = stream_id {
        sent["stream_id"] = Value::String(id.to_owned());
    }
    sent
}

fn content_parts(content: &Value) -> usize {
    content.as_array().map_or(1, Vec::len)
}

/// WS2h item 2: content parts a steer input contributes to the encoded history.
pub(in crate::upstream_websocket) fn steer_content_parts(input: &Value) -> usize {
    match input {
        Value::Array(items) => items
            .iter()
            .map(|item| item.get("content").map_or(1, content_parts))
            .sum(),
        _ => 1,
    }
}

pub(super) fn explicit_offset(
    slot: &ResponsesWsSlot,
    turn: &ResponsesWsTurn,
    history: Option<&History>,
) -> Option<history::ExplicitMatch> {
    let previous = turn.previous_response_id.as_ref()?;
    if slot.last_public_id.as_ref() != Some(previous) || slot.pending_steer_parts != 0 {
        return None;
    }
    // IDs and content must both match; an output transform can change the
    // text without changing its id. A pending steer cannot be proved from
    // its part count either: send the assembled transcript on a fresh lane.
    let history = history?;
    if let Some(tip) = &slot.last_tip {
        history.explicit(tip)
    } else {
        let checkpoint = slot.checkpoint.as_ref()?;
        history
            .continues(checkpoint)
            .then_some(history::ExplicitMatch {
                offset: checkpoint.input.len,
                projected_base: None,
            })
    }
}

/// A stored parent older than the lane's latest response. The upstream keeps
/// stored responses, so this lane's socket can continue any of them.
pub(super) fn stored_parent<'a>(
    slot: &'a ResponsesWsSlot,
    turn: &ResponsesWsTurn,
    history: Option<&History>,
) -> Option<(&'a Arc<pool::Anchor>, history::ExplicitMatch)> {
    let previous = turn.previous_response_id.as_deref()?;
    if slot.pending_steer_parts != 0 {
        return None;
    }
    let anchor = slot.stored.iter().rev().find(|a| a.public == previous)?;
    Some((anchor, history?.explicit(&anchor.tip)?))
}

pub(super) fn check_wire_spool_limit(
    body: &Value,
    delta: &Option<(String, usize)>,
    spool_bytes: usize,
    compact_size: Option<usize>,
) -> Option<usize> {
    if spool_bytes == 0 {
        return Some(0);
    }
    let limit = message_max_bytes();
    match delta {
        Some((_, offset)) => {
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
            (selected <= limit).then_some(selected)
        }
        None => {
            // `compact_size` from `History::measure` already includes expanded
            // `input` spool bytes, while non-`input` fields remain unexpanded.
            let total = match compact_size {
                Some(cs) => {
                    let non_input_spool = body
                        .as_object()
                        .map(|obj| {
                            obj.iter()
                                .filter(|(key, _)| key.as_str() != "input")
                                .map(|(_, value)| crate::payload::ws_spool_bytes(value))
                                .fold(0usize, usize::saturating_add)
                        })
                        .unwrap_or(0);
                    cs.saturating_add(non_input_spool)
                }
                None => spool_bytes.saturating_add(crate::upstream::serialized_json_len(body)),
            };
            (total <= limit).then_some(spool_bytes)
        }
    }
}

pub(super) fn finish_create(
    mut input: Vec<u8>,
    payload: &Value,
    stream_id: Option<&str>,
) -> Vec<u8> {
    input.push(b']');
    for (key, value) in payload.as_object().expect("create object") {
        if key == "input" || key == "stream_id" {
            continue;
        }
        input.push(b',');
        serde_json::to_writer(&mut input, key).expect("JSON key");
        input.push(b':');
        serde_json::to_writer(&mut input, value).expect("JSON field");
    }
    if let Some(id) = stream_id {
        input.extend_from_slice(b",\"stream_id\":");
        serde_json::to_writer(&mut input, id).expect("stream_id");
    }
    input.push(b'}');
    input
}

/// Disk reads run outside the async executor and only touch the selected suffix.
/// Keep the original marker-bearing body available for a definitive refusal.
pub(in crate::upstream_websocket) async fn encode_create(
    mut payload: Value,
    delta: Option<(String, usize)>,
    stream_id: Option<String>,
    spool_bytes: usize,
    compact_size: usize,
) -> Result<(Value, String), String> {
    if spool_bytes == 0 {
        let text = match delta {
            Some((id, offset)) => incremental_create(&payload, &id, offset, stream_id.as_deref()),
            None => {
                if let Some(sid) = &stream_id
                    && let Some(obj) = payload.as_object_mut()
                {
                    obj.insert("stream_id".into(), Value::String(sid.clone()));
                }
                let text = serde_json::to_string(&payload).expect("create JSON");
                if stream_id.is_some()
                    && let Some(obj) = payload.as_object_mut()
                {
                    obj.shift_remove("stream_id");
                }
                text
            }
        };
        return Ok((payload, text));
    }
    let storage = crate::payload::current().ok_or("missing request payload storage")?;
    tokio::task::spawn_blocking(move || -> io::Result<_> {
        // Include inline fields and leave room for the mux tag without
        // double-counting expanded input bytes already included in `compact_size`.
        let capacity = if delta.is_some() {
            spool_bytes.saturating_add(4096 + 128)
        } else {
            compact_size.max(spool_bytes).saturating_add(4096)
        };
        let mut out = Vec::with_capacity(capacity);
        if let Some((id, offset)) = delta {
            out.extend_from_slice(b"{\"previous_response_id\":");
            serde_json::to_writer(&mut out, &id)?;
            if let Some(sid) = &stream_id {
                out.extend_from_slice(b",\"stream_id\":");
                serde_json::to_writer(&mut out, sid)?;
            }
            for (key, value) in payload.as_object().unwrap() {
                if key == "previous_response_id" || key == "stream_id" {
                    continue;
                }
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
            if let Some(sid) = &stream_id
                && let Some(obj) = payload.as_object_mut()
            {
                obj.insert("stream_id".into(), Value::String(sid.clone()));
            }
            let write_res = crate::payload::write_json(&mut out, &payload, Some(&storage));
            if stream_id.is_some()
                && let Some(obj) = payload.as_object_mut()
            {
                obj.shift_remove("stream_id");
            }
            write_res?;
        }
        Ok((payload, String::from_utf8(out).map_err(io::Error::other)?))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

fn incremental_create(
    payload: &Value,
    parent: &str,
    offset: usize,
    stream_id: Option<&str>,
) -> String {
    let mut output = Vec::with_capacity(2048);
    let mut serializer = serde_json::Serializer::new(&mut output);
    let mut object = serde::Serializer::serialize_map(&mut serializer, None).unwrap();
    for (key, value) in payload.as_object().unwrap() {
        if key == "previous_response_id" || key == "stream_id" {
            continue;
        }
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
    if let Some(sid) = stream_id {
        object.serialize_entry("stream_id", sid).unwrap();
    }
    object.end().unwrap();
    String::from_utf8(output).expect("JSON is UTF-8")
}

/// WS2: synthetic warmup frames fed through the stream decoder when a warmup
/// turn cannot reach an upstream WebSocket (WS2c, WS6).
pub(crate) fn local_warmup_frames(model: &str) -> Vec<String> {
    let id = format!("resp_monoize_warmup_{}", uuid::Uuid::new_v4().simple());
    let created_at = jiff::Timestamp::now().as_second();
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
