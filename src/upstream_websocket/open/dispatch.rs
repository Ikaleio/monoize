use super::super::*;
use super::payload::{
    SavedHttpFields, WireDelta, create_payload, encode_create, finish_create,
    retain_codex_stream_options,
};
use super::{OpenContext, ReplayBackup, ResponsesWsTurnSource, TurnOpenError, UpstreamWsTarget};
use history::{Mark, ProjectedBase, SendPlan, SessionBaseline};
use tokio::time::Instant;

#[derive(Default)]
pub(super) struct ContinuationMatch {
    pub(super) delta: Option<SendPlan>,
    pub(super) matched_parent_public_id: Option<String>,
    pub(super) projected_base: Option<ProjectedBase>,
    pub(super) expected_slot: Option<(usize, u64)>,
    pub(super) baseline: Option<Arc<SessionBaseline>>,
    pub(super) upstream_base: Option<Mark>,
}

impl ContinuationMatch {
    fn reuse_strict_mark(&mut self, history: Option<&History>) {
        // Exact suffixes already have the correct upstream mark.
        if let (Some(h), Some(parent), Some(SendPlan::Suffix { offset, .. })) =
            (history, self.upstream_base, &self.delta)
            && *offset == parent.len
            && h.contains(parent)
        {
            self.upstream_base = None;
        }
    }

    pub(super) fn from_parent(parent: pool::ParentMatch) -> Self {
        Self {
            delta: Some(parent.plan),
            matched_parent_public_id: Some(parent.anchor.public.clone()),
            projected_base: parent.projected_base,
            expected_slot: parent.slot,
            baseline: parent.anchor.tip.baseline.clone(),
            upstream_base: Some(parent.anchor.tip.complete),
        }
    }

    fn prepare_delta(
        &mut self,
        payload: &mut Value,
        basis: &mut Option<history::Basis>,
    ) -> Option<WireDelta> {
        let plan = self.delta.take()?;
        let items = payload["input"]
            .as_array_mut()
            .expect("matched history input");
        if let (Some((complete, sha, projected)), SendPlan::Suffix { offset, .. }, Some(b)) =
            (self.projected_base.take(), &plan, basis.as_ref())
        {
            *basis = b.extend_from_mark(complete, sha, projected, &items[*offset..]);
        } else if let (Some(parent), Some(b)) = (self.upstream_base, basis.as_mut()) {
            b.advance(parent, &plan, items);
        }
        let controls = self
            .baseline
            .take()
            .zip(basis.as_mut().and_then(|b| b.baseline.as_mut()))
            .map(|(old, new)| {
                Arc::make_mut(new).inherit(&old);
                (old, new.clone())
            });
        Some(WireDelta { plan, controls })
    }
}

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
    replay_backup: Option<ReplayBackup>,
    lazy_replay_bytes: Option<usize>,
    saved_http: SavedHttpFields,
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

fn replay_plan(
    slot: &ResponsesWsSlot,
    cached: Option<Vec<u8>>,
    incremental: bool,
    spool_bytes: usize,
    compact_size: Option<usize>,
) -> (Option<ReplayBackup>, Option<usize>) {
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
        return (None, None);
    }
    if let Some(encoded) = cached {
        let snap = (encoded.len().saturating_add(spool_bytes) <= max_bytes)
            .then(|| history::save_ws_snapshot_raw(encoded).ok())
            .flatten()
            .map(ReplayBackup::Snapshot);
        return (snap, None);
    }
    let approx = compact_size.unwrap_or(4096);
    if approx.saturating_add(spool_bytes) <= max_bytes {
        (None, Some(approx))
    } else {
        (None, None)
    }
}

async fn prepare_create_wire(
    ctx: &OpenContext,
    turn: &ResponsesWsTurn,
    args: &mut DispatchArgs,
) -> Result<PreparedWire, TurnOpenError> {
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
    let incremental = args.continuation.delta.is_some();
    turn.state.set_dispatch(UpstreamDispatch::new(
        DispatchTransport::Websocket,
        args.continuation
            .delta
            .as_ref()
            .map(|plan| plan.reused_items(payload["input"].as_array().unwrap().len())),
    ));
    let history = args.history.take();
    args.continuation.reuse_strict_mark(history.as_ref());
    let compact_size = history.as_ref().map(|h| h.compact_size);
    let compact = history.and_then(|h| h.compact_input).map(|input| {
        // Only tag `compact` with `stream_id` when it is sent directly as
        // the non-incremental wire frame; replay snapshots must stay untagged.
        let tag = (!incremental && args.wire_spool_bytes == 0)
            .then_some(stream_id.as_deref())
            .flatten();
        finish_create(input, &payload, tag)
    });
    // Input is unchanged by the transport edits above. Reuse the exact JSON
    // emitted by the prefix pass; serialize only the final transport controls.
    let (payload, text, replay_backup, lazy_replay_bytes) = match compact {
        Some(bytes) if !incremental && args.wire_spool_bytes == 0 => {
            let (backup, lazy) =
                replay_plan(&args.slot, None, false, args.spool_bytes, compact_size);
            (
                payload,
                String::from_utf8(bytes).expect("JSON is UTF-8"),
                backup,
                lazy,
            )
        }
        cached => {
            // `WireDelta::write` never mutates `payload` permanently, so we can
            // hold the untouched `Value` in memory until `response.created`
            // instead of eagerly serializing multi-MiB JSON before every delta.
            let (backup, lazy) = replay_plan(
                &args.slot,
                cached,
                incremental,
                args.spool_bytes,
                compact_size,
            );
            let delta = args
                .continuation
                .prepare_delta(&mut payload, &mut args.basis);
            let (payload, text) = encode_create(
                payload,
                delta,
                stream_id,
                args.wire_spool_bytes,
                compact_size.unwrap_or(4096),
            )
            .await
            .map_err(TurnOpenError::Send)?;
            (payload, text, backup, lazy)
        }
    };
    Ok(PreparedWire {
        payload,
        text,
        replay_backup,
        lazy_replay_bytes,
        saved_http,
        incremental,
    })
}

pub(super) async fn dispatch_create_turn(
    ctx: &OpenContext,
    turn: &ResponsesWsTurn,
    mut args: DispatchArgs,
) -> Result<ResponsesWsTurnSource, TurnOpenError> {
    let multiplexed = args.slot.lease.as_ref().is_some_and(|l| l.hub.is_some());
    // Reserve the expanded suffix before allocating a contiguous WS frame.
    // Before the first write the original payload can still stream over HTTP.
    let Some(_expanded) = crate::resources::memory::Charge::reserve(
        crate::resources::memory::Kind::Work,
        args.wire_spool_bytes,
    ) else {
        args.slot.forget_session_state();
        return Err(TurnOpenError::Cold(args.body));
    };
    let mut wire = prepare_create_wire(ctx, turn, &mut args).await?;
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
    let captured = turn.state.capture_enabled().then(|| wire.text.clone());
    let stored = wire.payload.get("store") == Some(&Value::Bool(true));
    let write_start = Instant::now();
    let sent = args.session.send_create(wire.text, write_timeout).await;
    if let Some(frame) = captured
        && !matches!(sent, Err(SendCreateError::BeforeWrite(_)))
    {
        turn.state.capture_frame(frame);
    }
    let replay_backup = match sent {
        Ok(()) => wire.replay_backup.take().or_else(|| {
            let approx = wire.lazy_replay_bytes?;
            let charge = history::reserve_ws_snapshot_bytes(approx)?;
            Some(ReplayBackup::InMemory {
                payload: Box::new(wire.payload),
                compact_size: approx,
                _charge: charge,
            })
        }),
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
    };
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
        payload: replay_backup,
        basis: args.basis,
        sent_at,
        incremental: wire.incremental,
        multiplexed,
        spool_bytes: args.spool_bytes,
        matched_parent_public_id: args.continuation.matched_parent_public_id,
        stored,
    })
}
