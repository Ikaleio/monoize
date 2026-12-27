mod dispatch;
mod payload;
mod target;

use dispatch::{ContinuationMatch, DispatchArgs, dispatch_create_turn};
pub(crate) use payload::local_warmup_frames;
use payload::{check_wire_spool_limit, explicit_offset, stored_parent};
pub(super) use payload::{encode_create, steer_content_parts};
pub(crate) use target::UpstreamWsTarget;

use super::connect::DialError;
use super::*;
use crate::payload::Snapshot;
use tokio::time::Instant;

pub(crate) enum TurnOpenError {
    Cold(Value),
    /// WS2c: no `101`; the untouched encoded body is returned for HTTP fallback.
    Handshake {
        error: HandshakeError,
        body: Value,
    },
    Send(String),
}

pub(crate) enum ReplayBackup {
    Snapshot(Snapshot),
    InMemory {
        payload: Box<Value>,
        compact_size: usize,
        _charge: ByteCharge,
    },
}

impl ReplayBackup {
    pub(super) fn compact_size(&self) -> usize {
        match self {
            Self::Snapshot(snap) => snap.len(),
            Self::InMemory { compact_size, .. } => *compact_size,
        }
    }

    pub(super) async fn into_value(self) -> io::Result<Value> {
        match self {
            Self::Snapshot(snap) => snap.load::<Value>().await,
            Self::InMemory { payload, .. } => Ok(*payload),
        }
    }
}

pub(crate) struct ResponsesWsTurnSource {
    pub(super) slot: OwnedMutexGuard<ResponsesWsSlot>,
    pub(super) session: Option<Box<dyn ResponsesWsSession>>,
    pub(super) target: UpstreamWsTarget,
    pub(super) payload: Option<ReplayBackup>,
    pub(super) basis: Option<history::Basis>,
    pub(super) sent_at: Instant,
    pub(super) incremental: bool,
    pub(super) multiplexed: bool,
    pub(super) spool_bytes: usize,
    pub(super) matched_parent_public_id: Option<String>,
    /// The create asked the upstream to store its response.
    pub(super) stored: bool,
}

struct OpenContext {
    scope: pool::Scope,
    options: ResponsesOptions,
    pooled: bool,
    multiplex: bool,
    cold_frame_bytes: usize,
    /// Set when this turn runs on the connection's dedicated named-stream socket.
    preserve: Option<Arc<PreserveConnection>>,
}

impl OpenContext {
    fn checkout_mode(&self) -> pool::CheckoutMode {
        if self.multiplex {
            pool::CheckoutMode::SharedMux
        } else {
            pool::CheckoutMode::Single
        }
    }
}

type ColdLeaderSender = Arc<watch::Sender<Option<Result<(), DialError>>>>;

struct AcquiredSession {
    session: Option<Box<dyn ResponsesWsSession>>,
    need_pinned_hub_slot: Option<Arc<mux::Hub>>,
    parent: Option<pool::ParentMatch>,
    leader: Option<ColdLeaderSender>,
    path: &'static str,
}

fn check_same_route(
    slot: &ResponsesWsSlot,
    scope: pool::Scope,
    target: &UpstreamWsTarget,
    preserve: bool,
    matching_parent: bool,
) -> (Option<Arc<mux::Hub>>, bool) {
    let max_age =
        Duration::from_secs(crate::runtime_settings::current().responses_pool_max_age_secs as u64);
    let pinned_hub = slot
        .lease
        .as_ref()
        .and_then(|l| l.hub.as_ref())
        .filter(|h| {
            h.can_accept(scope.route, max_age)
                || (matching_parent && h.can_continue(&scope, max_age))
        })
        .cloned();
    let has_live_pinned = slot.session.is_some() || pinned_hub.is_some();
    let physical = slot
        .lease
        .as_ref()
        .map(|lease| {
            lease
                .hub
                .as_ref()
                .map_or(lease.scope.route, |hub| hub.route)
        })
        .or(slot.route);
    let same_route = has_live_pinned
        && (physical == Some(scope.route) || matching_parent)
        && slot.identity == scope.identity
        && (slot.policy == scope.policy || slot.stashed.is_empty())
        && slot
            .lease
            .as_ref()
            .is_none_or(|l| l.born.elapsed() < max_age)
        && slot.channel_id == target.channel_id
        && match &slot.preserve {
            Some(binding) => preserve && binding.serves(scope.route),
            None => !preserve,
        };
    (pinned_hub, same_route)
}

async fn acquire_session(
    ctx: &OpenContext,
    slot: &mut ResponsesWsSlot,
    turn: &ResponsesWsTurn,
    target: &UpstreamWsTarget,
    history: Option<&History>,
    pinned_hub: Option<Arc<mux::Hub>>,
    same_route: bool,
) -> Result<AcquiredSession, DialError> {
    let mut acquired = AcquiredSession {
        session: None,
        need_pinned_hub_slot: None,
        parent: None,
        leader: None,
        path: "pinned",
    };
    if same_route && slot.stashed.is_empty() {
        if let Some(held) = slot.session.take() {
            if ctx.pooled && slot.lease.as_ref().is_none_or(|lease| lease.hub.is_none()) {
                target.pool.replenish(target, ctx.scope);
            }
            acquired.session = Some(held);
        } else if let Some(hub) = pinned_hub {
            // The previous turn on this pinned WS lane released its `stream_id`
            // slot back to `hub`. Re-acquire a slot once continuation delta is known.
            acquired.need_pinned_hub_slot = Some(hub);
        }
        return Ok(acquired);
    }
    if let Some(mut held) = slot.session.take() {
        held.close().await;
    }
    slot.forget_session_state();
    slot.bind_scope(ctx.scope);
    if let Some(preserve) = &ctx.preserve {
        let key = turn.downstream_stream_id.clone();
        let (session, binding) = preserve
            .open_lane(target, ctx.scope, ctx.pooled, key)
            .await?;
        slot.preserve = Some(binding);
        acquired.session = Some(session);
        acquired.path = "preserve";
        return Ok(acquired);
    }
    if !ctx.pooled || slot.turn_state.is_some() {
        return Ok(acquired);
    }
    let eligible = (!turn.warmup && ctx.options.continuation != Some(false))
        .then_some(history)
        .flatten();
    let cont_wait =
        (!turn.detached).then(|| Duration::from_millis(target.timeout_ms.clamp(1, 500)));
    let make_query = || pool::ContinuationQuery {
        history: eligible,
        previous: turn.previous_response_id.as_deref(),
        wait: cont_wait,
        cold_frame_bytes: ctx.cold_frame_bytes,
    };
    let mut candidate = target
        .pool
        .checkout(
            ctx.scope,
            &target.channel_id,
            target.warm_floor(),
            ctx.options,
            make_query(),
            ctx.checkout_mode(),
        )
        .await;
    // Only a turn that can take HTTP instead never waits for a handshake.
    let dials = !turn.detached || ctx.options.transport == ResponsesTransport::PreferWs;
    if candidate.is_none() && ctx.multiplex && dials {
        match target.pool.cold(
            ctx.scope.route,
            usize::from(ctx.options.max_active_streams),
            ctx.cold_frame_bytes,
        ) {
            Some(pool::Cold::Leader(tx)) => acquired.leader = Some(tx),
            Some(pool::Cold::Joining(mut rx)) => {
                let outcome = rx
                    .wait_for(Option::is_some)
                    .await
                    .ok()
                    .and_then(|r| (*r).clone());
                if let Some(Err(error)) = outcome {
                    metrics::counter!("monoize_responses_transport_total", "path" => error.fallback_path()).increment(1);
                    return Err(error);
                }
                candidate = target
                    .pool
                    .checkout(
                        ctx.scope,
                        &target.channel_id,
                        target.warm_floor(),
                        ctx.options,
                        make_query(),
                        ctx.checkout_mode(),
                    )
                    .await;
            }
            None => {}
        }
    }
    if turn.detached || candidate.is_some() {
        target.pool.replenish(target, ctx.scope);
    }
    acquired.session = candidate.map(|mut c| {
        acquired.parent = c.parent;
        if acquired.parent.is_some() {
            slot.turn_state = c.lease.turn_state.take();
        }
        acquired.path = c.path;
        slot.lease = Some(c.lease);
        c.socket
    });
    Ok(acquired)
}

async fn try_moved_fork(
    ctx: &OpenContext,
    slot: &mut ResponsesWsSlot,
    acquired: &mut AcquiredSession,
    turn: &ResponsesWsTurn,
    target: &UpstreamWsTarget,
    history: &History,
) -> Option<ContinuationMatch> {
    let wait = (!turn.detached).then(|| Duration::from_millis(target.timeout_ms.clamp(1, 500)));
    let c = target
        .pool
        .fork(
            ctx.scope,
            history,
            turn.previous_response_id.as_deref(),
            ctx.options.auto_prefix,
            wait,
        )
        .await?;
    let parent = c.parent?;
    if let Some(mut held) = acquired.session.take() {
        held.close().await;
    }
    acquired.need_pinned_hub_slot = None;
    let same_hub = slot
        .lease
        .as_ref()
        .and_then(|l| l.hub.as_ref())
        .zip(c.lease.hub.as_ref())
        .is_some_and(|(old, new)| Arc::ptr_eq(old, new));
    if same_hub {
        slot.turn_state = None;
        acquired.path = "pinned_fork";
    } else {
        slot.forget_session_state();
        slot.bind_scope(ctx.scope);
        acquired.path = "moved_fork";
    }
    slot.lease = Some(c.lease);
    acquired.session = Some(c.socket);
    Some(ContinuationMatch::from_parent(parent))
}

async fn resolve_continuation(
    ctx: &OpenContext,
    slot: &mut ResponsesWsSlot,
    acquired: &mut AcquiredSession,
    turn: &ResponsesWsTurn,
    target: &UpstreamWsTarget,
    history: Option<&History>,
    pinned_delta: Option<history::SendPlan>,
) -> ContinuationMatch {
    let mut m = ContinuationMatch::default();
    // A warmup (`generate: false`) prepares the next turn on the same chain,
    // so it continues its parent like any other turn.
    if (acquired.session.is_none() && acquired.need_pinned_hub_slot.is_none())
        || ctx.options.continuation == Some(false)
    {
        return m;
    }
    if acquired.parent.is_none() {
        acquired.parent = preserve::parent(slot, turn, history, ctx.scope.policy);
    }
    if let Some(parent) = acquired.parent.take() {
        return ContinuationMatch::from_parent(parent);
    }
    if acquired.path != "pinned" {
        return m;
    }
    // Another turn on the shared hub may have reused the lane caching this
    // lane's last response; continuing from it would only earn a rejection.
    let own_parent = slot.lease.as_ref().is_none_or(pool::Lease::holds_parent);
    if own_parent
        && let Some(matched) = explicit_offset(slot, turn, history)
        && let Some(id) = slot.last_upstream_id.clone()
    {
        m.matched_parent_public_id = slot.last_public_id.clone();
        m.delta = Some(history::SendPlan::Suffix {
            parent_id: id,
            offset: matched.offset,
        });
        m.projected_base = matched.projected_base;
        m.expected_slot = slot.lease.as_ref().and_then(|lease| lease.held);
        m.baseline = slot.last_tip.as_ref().and_then(|tip| tip.baseline.clone());
    }
    if m.delta.is_none()
        && let Some((anchor, matched)) = stored_parent(slot, turn, history)
    {
        return ContinuationMatch::from_parent(pool::ParentMatch::explicit(anchor, matched));
    }
    if m.delta.is_none()
        && own_parent
        && let Some(tip) = slot.last_tip.as_ref()
        && let Some(plan) = pinned_delta
    {
        m.matched_parent_public_id = slot.last_public_id.clone();
        m.delta = Some(plan);
        m.expected_slot = slot.lease.as_ref().and_then(|lease| lease.held);
        m.baseline = tip.baseline.clone();
        m.upstream_base = Some(tip.complete);
    }
    if m.delta.is_some()
        || !ctx.options.forks()
        || slot.pending_steer_parts != 0
        || (turn.previous_response_id.is_none() && !ctx.options.auto_prefix)
    {
        return m;
    }
    let Some(h) = history else {
        return m;
    };
    // Only the lane's own tip has priority. Rank every sibling together,
    // including those sharing the pinned hub.
    if ctx.multiplex
        && let Some(moved) = try_moved_fork(ctx, slot, acquired, turn, target, h).await
    {
        return moved;
    }
    m
}

async fn reacquire_pinned_hub_slot(
    ctx: &OpenContext,
    slot: &mut ResponsesWsSlot,
    acquired: &mut AcquiredSession,
    continuation: &mut ContinuationMatch,
    turn: &ResponsesWsTurn,
    target: &UpstreamWsTarget,
) {
    let Some(hub) = acquired.need_pinned_hub_slot.take() else {
        return;
    };
    // Re-acquire an active `stream_id` slot on the pinned mux hub if the
    // previous turn recycled its slot. If saturated and non-continuation,
    // immediately check out any other hub with free capacity from the pool.
    let wait = (continuation.delta.is_some() && !turn.detached)
        .then(|| Duration::from_millis(target.timeout_ms.clamp(1, 500)));
    let parent = continuation.expected_slot.map(|slot| mux::ParentSlot {
        slot,
        reuse_slot: !ctx.options.forks(),
    });
    // No context is being reused: let the pool choose an idle writer instead
    // of blocking siblings behind the pinned lane's large full resend.
    let repack = continuation.delta.is_none() && ctx.cold_frame_bytes > pool::LARGE_COLD_FRAME;
    if !repack && let Some((sock, reg)) = hub.acquire_slot(&ctx.scope, wait, parent).await {
        if let Some(lease) = slot.lease.as_mut() {
            lease.stream = Some(reg);
        }
        acquired.session = Some(sock);
        return;
    }
    slot.forget_session_state();
    slot.bind_scope(ctx.scope);
    *continuation = ContinuationMatch::default();
    if ctx.pooled
        && !turn.detached
        && let Some(c) = target
            .pool
            .checkout(
                ctx.scope,
                &target.channel_id,
                target.warm_floor(),
                ctx.options,
                pool::ContinuationQuery {
                    cold_frame_bytes: ctx.cold_frame_bytes,
                    ..Default::default()
                },
                ctx.checkout_mode(),
            )
            .await
    {
        acquired.path = c.path;
        slot.lease = Some(c.lease);
        acquired.session = Some(c.socket);
    }
}

async fn dial_cold_session(
    ctx: &OpenContext,
    slot: &mut ResponsesWsSlot,
    leader: &mut Option<ColdLeaderSender>,
    turn: &ResponsesWsTurn,
    target: &UpstreamWsTarget,
    body: Value,
) -> Result<(Box<dyn ResponsesWsSession>, &'static str, Value), TurnOpenError> {
    if ctx.pooled && target.pool.backing_off(ctx.scope.route) {
        metrics::counter!("monoize_responses_transport_total", "path" => "http_ws_backoff")
            .increment(1);
        return Err(TurnOpenError::Cold(body));
    }
    if turn.is_disconnected() {
        return Err(TurnOpenError::Send(
            "client disconnected before WebSocket upgrade".into(),
        ));
    }
    if ctx.scope.generation != target.pool.generation() {
        return Err(TurnOpenError::Cold(body));
    }
    let permit = ctx.pooled.then(|| target.pool.reserve(target)).flatten();
    if ctx.multiplex && ctx.pooled && permit.is_none() {
        // No WS write has occurred. Do not turn channel saturation into
        // an untracked handshake per lane during a reconnect storm.
        metrics::counter!("monoize_responses_transport_total", "path" => "http_mux_capacity")
            .increment(1);
        return Err(TurnOpenError::Cold(body));
    }
    let socket = match connect_with_turn_state(target, slot.turn_state.as_deref()).await {
        Ok(io) => {
            if ctx.pooled {
                target.pool.succeeded(ctx.scope.route);
            }
            io
        }
        Err(error) => {
            // Local saturation is no upstream verdict and must not back off the route.
            if ctx.pooled && matches!(error, DialError::Handshake(_)) {
                target.pool.failed(ctx.scope);
            }
            if let Some(tx) = leader.take() {
                tx.send_replace(Some(Err(error.clone())));
            }
            metrics::counter!("monoize_responses_transport_total", "path" => error.fallback_path())
                .increment(1);
            return Err(error.into_open_error(body));
        }
    };
    // Measure socket lifetime from upgrade completion so a slow TCP/TLS
    // handshake does not age out a freshly established connection.
    let born = Instant::now();
    if let Some(permit) = permit {
        let mode = if ctx.multiplex && slot.turn_state.is_none() {
            pool::AttachMode::Mux {
                options: ctx.options,
                cold_frame_bytes: ctx.cold_frame_bytes,
            }
        } else {
            pool::AttachMode::Single
        };
        let c = target
            .pool
            .attach(ctx.scope, mode, socket, permit, born, "cold");
        slot.lease = Some(c.lease);
        target.pool.replenish(target, ctx.scope);
        return Ok((c.socket, c.path, body));
    }
    if ctx.pooled {
        metrics::counter!("monoize_responses_transport_total", "path" => "unpinned_capacity")
            .increment(1);
    }
    Ok((socket, "cold", body))
}

fn open_successor_turn(
    mut slot: OwnedMutexGuard<ResponsesWsSlot>,
    target: UpstreamWsTarget,
    body: Value,
    basis: Option<history::Basis>,
    turn: &ResponsesWsTurn,
    spool_bytes: usize,
    same_route: bool,
) -> Result<ResponsesWsTurnSource, TurnOpenError> {
    if turn.state.capture_enabled() {
        turn.state.capture_frame(body.to_string());
    }
    if !same_route || slot.stashed.is_empty() || slot.session.is_none() {
        slot.forget_session_state();
        return Err(TurnOpenError::Send(
            "the steering successor session is unavailable".to_string(),
        ));
    }
    let session = slot.session.take();
    Ok(ResponsesWsTurnSource {
        multiplexed: slot.lease.as_ref().is_some_and(|l| l.hub.is_some()),
        slot,
        session,
        target,
        payload: None,
        basis,
        sent_at: Instant::now(),
        incremental: false,
        spool_bytes,
        matched_parent_public_id: None,
        stored: false,
    })
}

async fn resolve_ready_session(
    ctx: &OpenContext,
    slot: &mut ResponsesWsSlot,
    mut acquired: AcquiredSession,
    continuation: &ContinuationMatch,
    turn: &ResponsesWsTurn,
    target: &UpstreamWsTarget,
    mut body: Value,
) -> Result<(Box<dyn ResponsesWsSession>, &'static str, Value), TurnOpenError> {
    // A full request contains pending steering. The original socket would
    // prepend it a second time, so replace it before writing any data.
    if continuation.delta.is_none() && slot.pending_steer_parts != 0 {
        if let Some(mut held) = acquired.session.take() {
            held.close().await;
        }
        slot.forget_session_state();
        slot.bind_scope(ctx.scope);
    }
    let (session, path) = match acquired.session {
        Some(session) => (session, acquired.path),
        None => {
            let (session, path, returned) =
                dial_cold_session(ctx, slot, &mut acquired.leader, turn, target, body).await?;
            body = returned;
            (session, path)
        }
    };
    if let Some(tx) = acquired.leader {
        tx.send_replace(Some(Ok(())));
    }
    if path != "pinned"
        && let Some(state) = session.handshake_turn_state()
    {
        slot.turn_state = Some(state);
    }
    if let Some(lease) = &mut slot.lease {
        lease.scope.hint = ctx.scope.hint;
        lease.scope.policy = ctx.scope.policy;
        lease.anchor = None;
        lease.held = continuation.expected_slot;
        lease.reusable = false;
    }
    Ok((session, path, body))
}

fn pinned_delta(
    slot: &ResponsesWsSlot,
    ctx: &OpenContext,
    turn: &ResponsesWsTurn,
    history: Option<&History>,
) -> Option<history::SendPlan> {
    if !ctx.options.auto_prefix
        || ctx.options.continuation == Some(false)
        || turn.previous_response_id.is_some()
        || slot.pending_steer_parts != 0
        || slot.identity != ctx.scope.identity
        || slot.policy != ctx.scope.policy
        || !slot.stashed.is_empty()
        || slot.lease.as_ref().is_some_and(|lease| {
            lease.scope.parent_route != ctx.scope.parent_route || !lease.holds_parent()
        })
    {
        return None;
    }
    history?.tail(slot.last_tip.as_ref()?, slot.last_upstream_id.as_deref()?)
}

fn prepare_slot_context(
    slot: &mut ResponsesWsSlot,
    ctx: &OpenContext,
    turn: &ResponsesWsTurn,
    target: &UpstreamWsTarget,
    body: &Value,
    history: &mut Option<History>,
) -> (Option<Arc<mux::Hub>>, bool, Option<history::SendPlan>) {
    // The encoder leaves out calls without a result. The parent still holds them, so the request
    // has to prove that it named the same ones.
    if !turn.detached
        && turn.previous_response_id.is_some()
        && ctx.options.dialect == ResponsesDialect::Standard
        && let (Some(history), Some(calls)) = (history.as_mut(), turn.state.unanswered_calls())
    {
        history.bind_unanswered_calls(calls, body);
    }
    slot.generation = ctx.scope.generation;
    slot.pool = Some(Arc::downgrade(&target.pool));
    if slot.updates.is_none() || slot.route != Some(ctx.scope.route) {
        slot.updates = Some(target.pool.updates());
        slot.reconcile_updates = Some(target.pool.reconcile_updates());
    }
    turn.state.steer_rejected.store(
        channel_rejects_steering(&ctx.scope.route),
        Ordering::Release,
    );
    slot.close_sink = preserve::close_sink(turn, ctx.preserve.is_some());
    let plan = pinned_delta(slot, ctx, turn, history.as_ref());
    let route = check_same_route(
        slot,
        ctx.scope,
        target,
        ctx.preserve.is_some(),
        plan.is_some() && slot.lease.is_some(),
    );
    if body.get("previous_response_id") == Some(&Value::Null) || !route.1 {
        slot.turn_state = None;
    }
    // Another model or transform policy may share the socket, never the parent.
    if slot.policy != ctx.scope.policy && slot.stashed.is_empty() {
        slot.clear_continuation_state();
    }
    slot.bind_scope(ctx.scope);
    (route.0, route.1, plan)
}

/// WS2h items 1–2 and WS18: obtains the lane session for this attempt and sends
/// the create frame (none for a successor).
pub(crate) async fn open_turn_source(
    turn: &ResponsesWsTurn,
    target: UpstreamWsTarget,
    body: Value,
    mut history: Option<History>,
    auth: &crate::auth::AuthResult,
    spool_bytes: usize,
) -> Result<ResponsesWsTurnSource, TurnOpenError> {
    let mut options = target.options;
    let scope = target.scope(auth, turn);
    if options.forks() && target.pool.refuses_forks(scope.static_route) {
        options.fork = Some(false);
    }
    let preserve = preserve::activation(turn, &target);
    let multiplex = options.multiplex == Some(true)
        && options.dialect == ResponsesDialect::Standard
        && preserve.is_none();
    let cold_frame_bytes = match &history {
        _ if !multiplex => 0,
        Some(history) if spool_bytes == 0 => history.compact_size,
        _ => crate::payload::expanded_json_len(&body),
    };
    let ctx = OpenContext {
        scope,
        options,
        pooled: options.pooled(),
        multiplex,
        cold_frame_bytes,
        preserve,
    };
    let mut slot = turn.lane.lock_slot().await;
    let (pinned_hub, same_route, pinned_plan) =
        prepare_slot_context(&mut slot, &ctx, turn, &target, &body, &mut history);
    let basis = history.as_ref().map(|h| h.basis.clone());
    if turn.successor.is_some() {
        return open_successor_turn(slot, target, body, basis, turn, spool_bytes, same_route);
    }
    let mut acquired = match acquire_session(
        &ctx,
        &mut slot,
        turn,
        &target,
        history.as_ref(),
        pinned_hub,
        same_route,
    )
    .await
    {
        Ok(acquired) => acquired,
        Err(error) => return Err(error.into_open_error(body)),
    };
    let mut continuation = resolve_continuation(
        &ctx,
        &mut slot,
        &mut acquired,
        turn,
        &target,
        history.as_ref(),
        pinned_plan,
    )
    .await;
    reacquire_pinned_hub_slot(
        &ctx,
        &mut slot,
        &mut acquired,
        &mut continuation,
        turn,
        &target,
    )
    .await;
    if acquired.session.is_none()
        && turn.detached
        && target.options.transport != ResponsesTransport::PreferWs
    {
        metrics::counter!("monoize_responses_transport_total", "path" => "http_miss").increment(1);
        return Err(TurnOpenError::Cold(body));
    }
    // A large transcript may have a tiny wire suffix. Size only the part
    // selected for materialization, before taking ownership of the HTTP body.
    let compact_size = history.as_ref().map(|h| h.compact_size);
    let Some(wire_spool_bytes) =
        check_wire_spool_limit(&body, &continuation.delta, spool_bytes, compact_size)
    else {
        metrics::counter!("monoize_responses_transport_total", "path" => "http_oversize")
            .increment(1);
        slot.forget_session_state();
        return Err(TurnOpenError::Cold(body));
    };
    let (session, path, body) = resolve_ready_session(
        &ctx,
        &mut slot,
        acquired,
        &continuation,
        turn,
        &target,
        body,
    )
    .await?;
    dispatch_create_turn(
        &ctx,
        turn,
        DispatchArgs {
            session,
            slot,
            target,
            body,
            history,
            basis,
            continuation,
            path,
            spool_bytes,
            wire_spool_bytes,
        },
    )
    .await
}
