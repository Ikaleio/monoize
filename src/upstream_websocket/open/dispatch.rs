use super::super::*;
use super::payload::{
    SavedHttpFields, capture_sent_payload, create_payload, encode_create, finish_create,
    retain_codex_stream_options,
};
use super::{
    ContinuationMatch, OpenContext, ResponsesWsTurnSource, TurnOpenError, UpstreamWsTarget,
};
use crate::payload::Snapshot;
use tokio::time::Instant;

pub(super) struct DispatchArgs {
    pub(super) session: Box<dyn ResponsesWsSession>,
    pub(super) slot: OwnedMutexGuard<ResponsesWsSlot>,
    pub(super) target: UpstreamWsTarget,
    pub(super) body: Value,
    pub(super) history: Option<History>,
    pub(super) basis: Option<history::Basis>,
    pub(super) continuation: ContinuationMatch,
    pub(super) path: &'static str,
    pub(super) spool_bytes: usize,
    pub(super) wire_spool_bytes: usize,
}

struct PreparedWire {
    payload: Value,
    text: String,
    cached: Option<Vec<u8>>,
    saved_http: SavedHttpFields,
    stream_id: Option<String>,
    incremental: bool,
}

/// The upstream `stream_id` of this lane: its mux slot on a shared hub, or the
/// client's verbatim name on the connection's dedicated socket.
fn wire_stream_id(slot: &ResponsesWsSlot) -> Option<String> {
    match &slot.preserve {
        Some(binding) => binding.key.clone(),
        None => slot
            .lease
            .as_ref()
            .and_then(|lease| lease.stream.as_ref())
            .map(|stream| stream.id().to_string()),
    }
}

fn build_replay_snapshot(
    slot: &ResponsesWsSlot,
    payload: &Value,
    text: &str,
    cached: Option<Vec<u8>>,
    incremental: bool,
    stream_id: Option<&str>,
    spool_bytes: usize,
) -> Result<Option<Snapshot>, TurnOpenError> {
    let max_bytes = message_max_bytes();
    let multiplexed = slot.lease.as_ref().is_some_and(|l| l.hub.is_some());
    // Keep only the one-shot validation retry, never the live JSON tree after send.
    // Once a shared hub has already received a valid `stream_id`-tagged frame,
    // non-incremental turns no longer need a `stream_id`-rejection replay backup.
    let needs_mux_replay = multiplexed
        && !slot
            .lease
            .as_ref()
            .and_then(|lease| lease.hub.as_ref())
            .is_some_and(|hub| hub.is_confirmed_mux());
    if !(incremental || needs_mux_replay) || spool_bytes > max_bytes {
        return Ok(None);
    }
    let encoded = match cached {
        Some(bytes) => bytes,
        None if !incremental && stream_id.is_none() && spool_bytes == 0 => text.as_bytes().to_vec(),
        None => serde_json::to_vec(payload).map_err(|e| TurnOpenError::Send(e.to_string()))?,
    };
    Ok((encoded.len().saturating_add(spool_bytes) <= max_bytes)
        .then(|| history::save_ws_snapshot_raw(encoded).ok())
        .flatten())
}

async fn prepare_create_wire(
    ctx: &OpenContext,
    turn: &ResponsesWsTurn,
    capture: Option<&mut Option<Value>>,
    args: &mut DispatchArgs,
    multiplexed: bool,
) -> Result<PreparedWire, TurnOpenError> {
    // P1 #2: When continuing via a projected orphan-stripped prefix, rebuild
    // next-turn `Basis` from the real complete upstream history (`projected_base`)
    // plus the sent suffix so unanswered calls remain accounted for on upstream
    // and continue cleanly across subsequent turns.
    if let (Some((complete, calls_sha, without_mark)), Some((_, offset)), Some(b)) = (
        args.continuation.projected_base.take(),
        &args.continuation.delta,
        &args.basis,
    ) && let Some(items) = args.body.get("input").and_then(Value::as_array)
    {
        args.basis = b.extend_from_mark(complete, calls_sha, without_mark, &items[*offset..]);
    }
    // An explicit continuation can fail the compatibility check even though
    // the client ID is valid. The downstream lane has reconstructed all input.
    let replay = turn.previous_response_id.is_some() && args.continuation.delta.is_none();
    if args.continuation.delta.is_none() && args.path == "pinned" {
        args.slot.turn_state = None;
    }
    let body = std::mem::take(&mut args.body);
    let saved_http = SavedHttpFields::capture(&body);
    let mut payload = create_payload(&args.slot, turn, body, ctx.options.dialect);
    if let Some(parent) = turn.external_parent.as_ref().filter(|_| replay) {
        payload["previous_response_id"] = Value::String(parent.clone());
    } else if replay && ctx.options.dialect == ResponsesDialect::Standard {
        payload["previous_response_id"] = Value::Null;
    }
    if let Some(obj) = payload.as_object_mut() {
        obj.shift_remove("stream_id");
        if ctx.options.dialect == ResponsesDialect::Codex {
            obj.insert("store".into(), Value::Bool(false));
            retain_codex_stream_options(obj);
        }
    }
    let stream_id = wire_stream_id(&args.slot);
    let delta = args.continuation.delta.take();
    let incremental = delta.is_some();
    turn.state.set_dispatch(UpstreamDispatch::new(
        DispatchTransport::Websocket,
        delta.as_ref().map(|(_, offset)| *offset),
    ));
    if let Some(capture) = capture {
        *capture = Some(capture_sent_payload(
            &payload,
            delta.as_ref(),
            stream_id.as_deref(),
        ));
    }
    let history = args.history.take();
    let compact_size = history.as_ref().map(|h| h.compact_size);
    let cached = history.and_then(|h| h.compact_input);
    let compact = cached
        .filter(|_| {
            args.wire_spool_bytes == 0
                || ((incremental || multiplexed) && args.spool_bytes <= message_max_bytes())
        })
        .map(|input| {
            // Only tag `compact` with `stream_id` when it is sent directly as
            // the non-incremental wire frame; replay snapshots must stay untagged.
            let tag = (!incremental && args.wire_spool_bytes == 0)
                .then_some(stream_id.as_deref())
                .flatten();
            finish_create(input, &payload, tag)
        });
    // Input is unchanged by the transport edits above. Reuse the exact JSON
    // emitted by the prefix pass; serialize only the final transport controls.
    let (payload, text, cached) = match compact {
        Some(bytes) if !incremental && args.wire_spool_bytes == 0 => (
            payload,
            String::from_utf8(bytes).expect("JSON is UTF-8"),
            None,
        ),
        cached => {
            let (payload, text) = encode_create(
                payload,
                delta,
                stream_id.clone(),
                args.wire_spool_bytes,
                compact_size.unwrap_or(4096),
            )
            .await
            .map_err(TurnOpenError::Send)?;
            (payload, text, cached)
        }
    };
    Ok(PreparedWire {
        payload,
        text,
        cached,
        saved_http,
        stream_id,
        incremental,
    })
}

pub(super) async fn dispatch_create_turn(
    ctx: &OpenContext,
    turn: &ResponsesWsTurn,
    capture: Option<&mut Option<Value>>,
    mut args: DispatchArgs,
) -> Result<ResponsesWsTurnSource, TurnOpenError> {
    let multiplexed = args.slot.lease.as_ref().is_some_and(|l| l.hub.is_some());
    let wire = prepare_create_wire(ctx, turn, capture, &mut args, multiplexed).await?;
    let bytes = wire.text.len();
    if bytes > message_max_bytes() {
        metrics::counter!("monoize_responses_transport_total", "path" => "http_oversize")
            .increment(1);
        args.slot.forget_session_state();
        return Err(TurnOpenError::Cold(wire.saved_http.restore(wire.payload)));
    }
    if turn.is_disconnected() {
        args.slot.forget_session_state();
        return Err(TurnOpenError::Send(
            "WebSocket create cancelled before send".into(),
        ));
    }
    if ctx.scope.generation != args.target.pool.generation() {
        args.slot.forget_session_state();
        return Err(TurnOpenError::Cold(wire.saved_http.restore(wire.payload)));
    }
    let write_timeout = super::super::write_timeout(args.target.timeout_ms, bytes);
    let replay_snapshot = build_replay_snapshot(
        &args.slot,
        &wire.payload,
        &wire.text,
        wire.cached,
        wire.incremental,
        wire.stream_id.as_deref(),
        args.spool_bytes,
    )?;

    let stored = wire.payload.get("store") == Some(&Value::Bool(true));
    let write_start = Instant::now();
    match args.session.send_create(wire.text, write_timeout).await {
        Ok(()) => drop(wire.payload),
        Err(SendCreateError::BeforeWrite(_error)) => {
            // Nothing was written to the upstream socket: fall back cleanly to
            // HTTP SSE with the untouched body, NEVER reporting delivery_unknown!
            args.slot.forget_session_state();
            return Err(TurnOpenError::Cold(wire.saved_http.restore(wire.payload)));
        }
        Err(SendCreateError::Uncertain(error)) => {
            drop(wire.payload);
            metrics::counter!("monoize_responses_ws_delivery_unknown_total").increment(1);
            args.slot.forget_session_state();
            return Err(TurnOpenError::Send(error));
        }
    }
    let sent_at = Instant::now();
    metrics::histogram!("monoize_responses_ws_send_seconds")
        .record(write_start.elapsed().as_secs_f64());
    metrics::counter!("monoize_responses_transport_total", "path" => args.path).increment(1);
    metrics::counter!("monoize_responses_ws_bytes_total", "input" => if wire.incremental { "delta" } else { "full" }).increment(bytes as u64);
    tracing::debug!(
        path = args.path,
        incremental = wire.incremental,
        bytes,
        multiplexed,
        "sent Responses create"
    );
    metrics::counter!("monoize_responses_ws_create_total", "input" => if wire.incremental { "delta" } else if turn.previous_response_id.is_some() { "full_resend" } else { "full" }).increment(1);
    Ok(ResponsesWsTurnSource {
        slot: args.slot,
        session: Some(args.session),
        target: args.target,
        payload: replay_snapshot,
        basis: args.basis,
        sent_at,
        incremental: wire.incremental,
        multiplexed,
        spool_bytes: args.spool_bytes,
        matched_parent_public_id: args.continuation.matched_parent_public_id,
        stored,
    })
}
