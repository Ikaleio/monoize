mod dispatch;
mod payload;

use dispatch::{DispatchArgs, dispatch_create_turn};
pub(crate) use payload::local_warmup_frames;
use payload::{check_wire_spool_limit, explicit_offset};
pub(super) use payload::{encode_create, steer_content_parts};

use super::connect::{DialError, connect_responses_websocket_by};
use super::*;
use crate::payload::Snapshot;
use tokio::time::Instant;

const DYNAMIC_AFFINITY_HEADERS: [&str; 2] = ["x-session-affinity", "x-opencode-session"];
const PER_REQUEST_HEADERS: [&str; 1] = ["x-client-request-id"];

#[derive(Clone)]
pub(crate) struct UpstreamWsTarget {
    pub(crate) pool: Arc<WsPool>,
    pub(crate) options: ResponsesOptions,
    pub(crate) identity: Option<history::Digest>,
    pub(crate) policy: history::Digest,
    pub(crate) provider_id: String,
    pub(crate) base_url: String,
    pub(crate) static_base_url: String,
    pub(crate) static_headers: Vec<(String, String)>,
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
    pub(super) payload: Option<Snapshot>,
    pub(super) basis: Option<history::Basis>,
    pub(super) sent_at: Instant,
    pub(super) incremental: bool,
    pub(super) multiplexed: bool,
    pub(super) spool_bytes: usize,
    pub(super) matched_parent_public_id: Option<String>,
}

impl UpstreamWsTarget {
    pub(super) fn warm_floor(&self) -> usize {
        if self.options.dialect == ResponsesDialect::Standard
            && self.options.transport != ResponsesTransport::Http
        {
            usize::from(self.options.min_warm_connections.min(256))
        } else {
            0
        }
    }

    pub(super) fn has_dynamic_affinity(&self) -> bool {
        self.headers.iter().any(|(name, _)| {
            DYNAMIC_AFFINITY_HEADERS
                .iter()
                .any(|h| name.eq_ignore_ascii_case(h))
        })
    }

    fn route_digest(&self, base_url: &str, raw_headers: &[(String, String)]) -> history::Digest {
        // Channel-level physical transport identity ONLY:
        // excludes `upstream_model`, `policy`, continuation/fork/warm options,
        // per-request IDs, and global `generation` so compatible requests share
        // the physical WS pool while distinct handshake headers stay isolated.
        let mut headers = std::collections::BTreeMap::new();
        for (name, value) in raw_headers {
            if PER_REQUEST_HEADERS
                .iter()
                .any(|h| name.eq_ignore_ascii_case(h))
            {
                continue;
            }
            headers.insert(name.to_ascii_lowercase(), value.as_str());
        }
        history::digest(&(
            &self.provider_id,
            &self.channel_id,
            base_url,
            headers,
            &self.proxy,
            self.options.dialect,
            self.options.transport,
            self.options.multiplex,
            self.timeout_ms,
            crate::runtime_settings::current().responses_ws_message_max_bytes,
        ))
    }

    pub(super) fn route(&self) -> history::Digest {
        self.route_digest(&self.base_url, &self.headers)
    }

    pub(super) fn static_route(&self) -> history::Digest {
        let mut headers = std::collections::BTreeMap::new();
        for (name, value) in &self.static_headers {
            if DYNAMIC_AFFINITY_HEADERS
                .iter()
                .chain(PER_REQUEST_HEADERS.iter())
                .any(|h| name.eq_ignore_ascii_case(h))
            {
                continue;
            }
            headers.insert(name.to_ascii_lowercase(), value.as_str());
        }
        history::digest(&(
            &self.provider_id,
            &self.channel_id,
            &self.static_base_url,
            headers,
            &self.proxy,
            self.options.dialect,
            self.options.transport,
            self.options.multiplex,
            self.timeout_ms,
            crate::runtime_settings::current().responses_ws_message_max_bytes,
        ))
    }

    fn scope(&self, auth: &crate::auth::AuthResult, turn: &ResponsesWsTurn) -> pool::Scope {
        let generation = self.pool.generation();
        let route = self.route();
        let static_route = self.static_route();
        let has_dynamic_affinity = self.has_dynamic_affinity();
        let session = self.identity.or_else(|| {
            (!turn.detached)
                .then(|| history::digest(&("ws", turn.connection_id, turn.body_session)))
        });
        // A client-controlled hint is never an authorization boundary.
        let identity = session
            .map(|id| history::digest(&(principal(auth), &auth.transforms, id, turn.body_session)));
        pool::Scope {
            route,
            static_route,
            has_dynamic_affinity,
            identity,
            generation,
            policy: self.policy,
        }
    }
}

pub(super) async fn connect_with_turn_state(
    target: &UpstreamWsTarget,
    turn_state: Option<&str>,
) -> Result<Box<dyn ResponsesWsSession>, DialError> {
    // The dial timeout includes the permit wait.
    let timeout_ms = target.timeout_ms.max(1);
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let Some(_dial) = target.pool.dial_permit(&target.channel_id, deadline).await else {
        return Err(DialError::Saturated);
    };
    let mut overridden;
    let headers = if let Some(turn_state) = turn_state {
        overridden = target.headers.clone();
        overridden.retain(|(name, _)| !name.eq_ignore_ascii_case(TURN_STATE_HEADER));
        overridden.push((TURN_STATE_HEADER.to_string(), turn_state.to_string()));
        &overridden
    } else {
        &target.headers
    };
    let start = Instant::now();
    let result = connect_responses_websocket_by(
        &target.base_url,
        headers,
        target.proxy.as_deref(),
        deadline,
        timeout_ms,
    )
    .await;
    metrics::counter!("monoize_responses_ws_handshake_total", "result" => if result.is_ok() { "ok" } else { "error" }).increment(1);
    metrics::histogram!("monoize_responses_ws_handshake_seconds")
        .record(start.elapsed().as_secs_f64());
    result.map_err(DialError::Handshake)
}

struct OpenContext {
    scope: pool::Scope,
    options: ResponsesOptions,
    pooled: bool,
    multiplex: bool,
}

type ColdLeaderSender = Arc<watch::Sender<Option<Result<(), DialError>>>>;

struct AcquiredSession {
    session: Option<Box<dyn ResponsesWsSession>>,
    need_pinned_hub_slot: Option<Arc<mux::Hub>>,
    parent: Option<(Arc<pool::Anchor>, usize, Option<history::ProjectedBase>)>,
    leader: Option<ColdLeaderSender>,
    path: &'static str,
}

#[derive(Default)]
struct ContinuationMatch {
    delta: Option<(String, usize)>,
    matched_parent_public_id: Option<String>,
    projected_base: Option<history::ProjectedBase>,
}

fn check_same_route(
    slot: &ResponsesWsSlot,
    scope: pool::Scope,
    target: &UpstreamWsTarget,
) -> (Option<Arc<mux::Hub>>, bool) {
    let max_age =
        Duration::from_secs(crate::runtime_settings::current().responses_pool_max_age_secs as u64);
    let pinned_hub = slot
        .lease
        .as_ref()
        .and_then(|l| l.hub.as_ref())
        .filter(|h| h.can_accept(scope.route, max_age))
        .cloned();
    let has_live_pinned = slot.session.is_some() || pinned_hub.is_some();
    let same_route = has_live_pinned
        && slot.route == Some(scope.route)
        && slot.identity == scope.identity
        && slot.policy == scope.policy
        && slot
            .lease
            .as_ref()
            .is_none_or(|l| l.born.elapsed() < max_age)
        && slot.channel_id == target.channel_id
        && slot.upstream_model == target.upstream_model;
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
    };
    let mut candidate = target
        .pool
        .checkout(
            ctx.scope,
            &target.channel_id,
            target.warm_floor(),
            ctx.options,
            make_query(),
        )
        .await;
    if candidate.is_none() && ctx.multiplex && !turn.detached {
        match target.pool.cold(ctx.scope.route) {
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
    let (anchor, offset, proj) = c.parent?;
    if let Some(mut held) = acquired.session.take() {
        held.close().await;
    }
    acquired.need_pinned_hub_slot = None;
    slot.forget_session_state();
    slot.bind_scope(ctx.scope);
    slot.lease = Some(c.lease);
    acquired.session = Some(c.socket);
    acquired.path = "moved_fork";
    Some(ContinuationMatch {
        delta: Some((anchor.id.clone(), offset)),
        matched_parent_public_id: Some(anchor.public.clone()),
        projected_base: proj,
    })
}

async fn resolve_continuation(
    ctx: &OpenContext,
    slot: &mut ResponsesWsSlot,
    acquired: &mut AcquiredSession,
    turn: &ResponsesWsTurn,
    target: &UpstreamWsTarget,
    history: Option<&History>,
) -> ContinuationMatch {
    let mut m = ContinuationMatch::default();
    if (acquired.session.is_none() && acquired.need_pinned_hub_slot.is_none())
        || turn.warmup
        || ctx.options.continuation == Some(false)
    {
        return m;
    }
    if let Some((anchor, offset, proj)) = acquired.parent.take() {
        m.matched_parent_public_id = Some(anchor.public.clone());
        m.delta = Some((anchor.id.clone(), offset));
        m.projected_base = proj;
        return m;
    }
    if acquired.path != "pinned" {
        return m;
    }
    if let Some(matched) = explicit_offset(slot, turn, history)
        && let Some(id) = slot.last_upstream_id.clone()
    {
        m.matched_parent_public_id = slot.last_public_id.clone();
        m.delta = Some((id, matched.offset));
        m.projected_base = matched.projected_base;
    }
    if m.delta.is_none()
        && ctx.options.auto_prefix
        && turn.previous_response_id.is_none()
        && slot.pending_steer_parts == 0
        && let Some(h) = history
        && let Some(tip) = slot.last_tip.as_ref()
        && let Some(offset) = h.tail(tip)
        && let Some(id) = slot.last_upstream_id.clone()
    {
        m.matched_parent_public_id = slot.last_public_id.clone();
        m.delta = Some((id, offset));
    }
    // Check sibling anchors on the pinned hub itself.
    if m.delta.is_none()
        && ctx.options.fork == Some(true)
        && slot.pending_steer_parts == 0
        && let Some(hub) = acquired
            .need_pinned_hub_slot
            .as_ref()
            .or_else(|| slot.lease.as_ref().and_then(|l| l.hub.as_ref()))
        && let Some(h) = history
        && let Some((anchor, offset, proj)) = hub.parent(
            h,
            turn.previous_response_id.as_deref(),
            ctx.scope.identity,
            ctx.scope.policy,
            ctx.options.auto_prefix,
        )
    {
        acquired.path = "pinned_fork";
        slot.turn_state = None;
        m.matched_parent_public_id = Some(anchor.public.clone());
        m.delta = Some((anchor.id.clone(), offset));
        m.projected_base = proj;
    }
    // A pre-existing registration can be on a different shared hub.
    if m.delta.is_none()
        && ctx.options.fork == Some(true)
        && ctx.multiplex
        && slot.pending_steer_parts == 0
        && (turn.previous_response_id.is_some() || ctx.options.auto_prefix)
        && let Some(h) = history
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
    if let Some((sock, reg)) = hub.acquire_slot(ctx.scope.identity, wait).await {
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
                pool::ContinuationQuery::default(),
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
                fork: ctx.options.fork == Some(true),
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
    capture: Option<&mut Option<Value>>,
    spool_bytes: usize,
    same_route: bool,
) -> Result<ResponsesWsTurnSource, TurnOpenError> {
    if let Some(capture) = capture {
        *capture = Some(body);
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
        lease.anchor = None;
        lease.reusable = false;
    }
    Ok((session, path, body))
}

fn prepare_slot_context(
    slot: &mut ResponsesWsSlot,
    ctx: &OpenContext,
    turn: &ResponsesWsTurn,
    target: &UpstreamWsTarget,
    body: &Value,
    history: &mut Option<History>,
) -> (Option<Arc<mux::Hub>>, bool) {
    // P1 #2: Only allow projected orphan-stripped continuations when BOTH the
    // connection-local terminal had unanswered calls AND the actual
    // post-transform, pre-orphan-strip request carried those exact calls.
    if !turn.detached
        && turn.previous_response_id.is_some()
        && ctx.options.dialect == ResponsesDialect::Standard
        && turn.parent_calls.is_some()
        && let (Some(h), Some(post_calls)) = (history.as_mut(), turn.state.post_transform_calls())
    {
        h.bind_parent_calls(post_calls, body);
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
    check_same_route(slot, ctx.scope, target)
}

/// WS2h items 1–2 and WS18: obtains the lane session for this attempt and sends
/// the create frame (none for a successor).
pub(crate) async fn open_turn_source(
    turn: &ResponsesWsTurn,
    target: UpstreamWsTarget,
    body: Value,
    mut history: Option<History>,
    auth: &crate::auth::AuthResult,
    capture: Option<&mut Option<Value>>,
    spool_bytes: usize,
) -> Result<ResponsesWsTurnSource, TurnOpenError> {
    let options = target.options;
    let ctx = OpenContext {
        scope: target.scope(auth, turn),
        options,
        pooled: options.pooled(),
        multiplex: options.multiplex == Some(true) && options.dialect == ResponsesDialect::Standard,
    };
    let mut slot = turn.lane.lock_slot().await;
    let (pinned_hub, same_route) =
        prepare_slot_context(&mut slot, &ctx, turn, &target, &body, &mut history);
    let basis = history.as_ref().map(|h| h.basis.clone());
    if turn.successor.is_some() {
        return open_successor_turn(slot, target, body, basis, capture, spool_bytes, same_route);
    }
    if body.get("previous_response_id") == Some(&Value::Null)
        || slot.route != Some(ctx.scope.route)
        || slot.identity != ctx.scope.identity
        || !same_route
    {
        slot.turn_state = None;
        slot.bind_scope(ctx.scope);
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
        capture,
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
