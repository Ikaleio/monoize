use super::*;
use crate::error::StreamErrorDetails;
use crate::settlement;
use crate::upstream::reader::{Ending, Meter};
use crate::urp::{ApiError, Usage};
use jiff::Timestamp;

const UPSTREAM_RESPONSE_MODEL_MAX_CHARS: usize = 200;

pub(super) fn mismatched_upstream_response_model(sent: &str, observed: &str) -> Option<String> {
    let observed = observed.trim();
    if observed.is_empty() {
        return None;
    }
    let bounded: String = observed
        .chars()
        .take(UPSTREAM_RESPONSE_MODEL_MAX_CHARS)
        .collect();
    let sent = sent.trim();
    if !sent.is_empty() && sent.eq_ignore_ascii_case(&bounded) {
        return None;
    }
    Some(bounded)
}

/// The error code of a request whose client left.
pub(super) const CLIENT_GONE: &str = "client_gone";

#[must_use]
pub(super) struct PendingRequestLogGuard {
    armed: bool,
    request_id: String,
    lifecycle: std::sync::Arc<crate::app::RequestLogLifecycle>,
    user_store: crate::users::UserStore,
    started_at: std::time::Instant,
    pending_request_logs: std::sync::Arc<dashmap::DashMap<String, InsertRequestLog>>,
    request_log_admissions:
        std::sync::Arc<dashmap::DashMap<String, std::sync::Arc<crate::app::RequestLogLifecycle>>>,
}

impl PendingRequestLogGuard {
    /// Revoke an admission for a local warmup. Drop removes both indexes
    /// and completes the tracker without scheduling a fallback terminal.
    pub(super) fn cancel(mut self) {
        if let Some(reservation) = self.lifecycle.try_schedule_terminal() {
            reservation.cancel_pending();
            self.armed = false;
        }
    }
}

impl Drop for PendingRequestLogGuard {
    fn drop(&mut self) {
        // Failed admission must release the tracker without claiming a terminal.
        if !self.armed {
            self.pending_request_logs.remove(&self.request_id);
            self.request_log_admissions
                .remove_if(&self.request_id, |_, current| {
                    std::sync::Arc::ptr_eq(current, &self.lifecycle)
                });
            self.lifecycle.complete_terminal_task();
            return;
        }
        let Some(reservation) = self.lifecycle.try_schedule_terminal() else {
            return;
        };
        let Some(log) = self
            .pending_request_logs
            .get(&self.request_id)
            .map(|entry| entry.value().clone())
        else {
            self.request_log_admissions
                .remove_if(&self.request_id, |_, current| {
                    std::sync::Arc::ptr_eq(current, &self.lifecycle)
                });
            self.lifecycle.complete_terminal_task();
            return;
        };
        let log = guard_fallback_terminal_log(
            log,
            &self.request_id,
            self.started_at.elapsed().as_millis() as u64,
        );
        spawn_claimed_terminal_log(
            self.user_store.clone(),
            self.request_log_admissions.clone(),
            ClaimedRequestLogTerminal {
                request_id: self.request_id.clone(),
                lifecycle: self.lifecycle.clone(),
                reservation,
            },
            log,
        );
    }
}

fn aborted_fallback_terminal_log(
    mut log: InsertRequestLog,
    request_id: &str,
    duration_ms: u64,
) -> InsertRequestLog {
    log.request_id = Some(request_id.to_string());
    log.status = REQUEST_LOG_STATUS_ERROR.to_string();
    log.charge_nano_usd = None;
    log.billing_breakdown_json = None;
    log.error_code = Some("request_finalization_aborted".to_string());
    log.error_message = Some("request ended before terminal log scheduling".to_string());
    log.error_http_status = Some(StatusCode::INTERNAL_SERVER_ERROR.as_u16());
    log.duration_ms = Some(duration_ms);
    log
}

fn client_gone_fallback_terminal_log(
    mut log: InsertRequestLog,
    request_id: &str,
    duration_ms: u64,
) -> InsertRequestLog {
    log.request_id = Some(request_id.to_string());
    log.status = REQUEST_LOG_STATUS_CLIENT_GONE.to_string();
    log.charge_nano_usd = None;
    log.billing_breakdown_json = None;
    log.error_code = Some(CLIENT_GONE.to_string());
    log.error_message = Some("client disconnected".to_string());
    log.error_http_status = Some(499);
    log.duration_ms = Some(duration_ms);
    log
}

fn guard_fallback_terminal_log(
    log: InsertRequestLog,
    request_id: &str,
    duration_ms: u64,
) -> InsertRequestLog {
    if std::thread::panicking() {
        aborted_fallback_terminal_log(log, request_id, duration_ms)
    } else {
        client_gone_fallback_terminal_log(log, request_id, duration_ms)
    }
}

fn apply_client_gone_if_needed(log: &mut InsertRequestLog, client_gone: bool) {
    if !client_gone || log.status != REQUEST_LOG_STATUS_SUCCESS {
        return;
    }
    log.status = REQUEST_LOG_STATUS_CLIENT_GONE.to_string();
    log.error_code = Some(CLIENT_GONE.to_string());
    log.error_message = Some("client disconnected".to_string());
    log.error_http_status = Some(499);
}

pub(crate) fn apply_usage_fields(log: &mut InsertRequestLog, usage: Option<&Usage>) {
    let Some(usage) = usage.filter(|usage| settlement::has_counts(usage)) else {
        return;
    };
    let counts = usage.total();
    let used = |count: Option<u64>| count.filter(|count| *count > 0);
    log.input_tokens = counts.input;
    log.output_tokens = counts.output;
    log.cache_read_tokens = used(counts.cache_read);
    log.cache_creation_tokens = used(counts.cache_write);
    log.tool_prompt_tokens = used(counts.tool_prompt);
    log.reasoning_tokens = used(counts.reasoning);
    log.accepted_prediction_tokens = used(counts.accepted_prediction);
    log.rejected_prediction_tokens = used(counts.rejected_prediction);
    log.usage_breakdown_json = Some(build_usage_breakdown(usage, &counts));
}

struct ClaimedRequestLogTerminal {
    request_id: String,
    lifecycle: std::sync::Arc<crate::app::RequestLogLifecycle>,
    reservation: crate::db_cache::RequestLogReservation,
}

struct RequestLogTerminalTaskCompletion {
    lifecycle: std::sync::Arc<crate::app::RequestLogLifecycle>,
}

impl Drop for RequestLogTerminalTaskCompletion {
    fn drop(&mut self) {
        self.lifecycle.complete_terminal_task();
    }
}

fn canonical_request_id(request_id: Option<&str>) -> Option<String> {
    request_id
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn claim_request_log_terminal(
    state: &AppState,
    request_id: Option<&str>,
) -> Option<ClaimedRequestLogTerminal> {
    let Some(request_id) = canonical_request_id(request_id) else {
        tracing::error!("terminal request log is missing its canonical request id");
        return None;
    };
    let Some(lifecycle) = state
        .request_log_admissions
        .get(&request_id)
        .map(|entry| entry.value().clone())
    else {
        tracing::error!(request_id, "terminal request log is missing its lifecycle");
        return None;
    };
    let Some(reservation) = lifecycle.try_schedule_terminal() else {
        tracing::debug!(request_id, "request-log terminal was already scheduled");
        return None;
    };
    Some(ClaimedRequestLogTerminal {
        request_id,
        lifecycle,
        reservation,
    })
}

fn spawn_claimed_terminal_log(
    user_store: crate::users::UserStore,
    admissions: std::sync::Arc<
        dashmap::DashMap<String, std::sync::Arc<crate::app::RequestLogLifecycle>>,
    >,
    claim: ClaimedRequestLogTerminal,
    log: InsertRequestLog,
) {
    claim.reservation.mark_terminal();
    tokio::spawn(async move {
        let _completion = RequestLogTerminalTaskCompletion {
            lifecycle: claim.lifecycle.clone(),
        };
        if let Err(error) = user_store
            .finalize_reserved_request_log(log, claim.reservation)
            .await
        {
            tracing::error!(
                request_id = claim.request_id,
                "failed to enqueue terminal request log: {error}"
            );
        }
        admissions.remove_if(&claim.request_id, |_, current| {
            std::sync::Arc::ptr_eq(current, &claim.lifecycle)
        });
    });
}

fn request_created_at(started_at: std::time::Instant) -> Timestamp {
    Timestamp::now() - started_at.elapsed()
}

fn publish_request_log_admission(
    admissions: &dashmap::DashMap<String, std::sync::Arc<crate::app::RequestLogLifecycle>>,
    request_id: &str,
    admission: crate::db_cache::RequestLogReservation,
    tracker: crate::app::RequestLogTaskTracker,
) -> Result<std::sync::Arc<crate::app::RequestLogLifecycle>, ()> {
    match admissions.entry(request_id.to_string()) {
        dashmap::mapref::entry::Entry::Vacant(entry) => {
            let lifecycle =
                std::sync::Arc::new(crate::app::RequestLogLifecycle::new(admission, tracker));
            entry.insert(lifecycle.clone());
            Ok(lifecycle)
        }
        dashmap::mapref::entry::Entry::Occupied(_) => Err(()),
    }
}

/// Request identity and timing shared by pending and terminal snapshots.
#[derive(Clone, Copy)]
pub(super) struct RequestLogContext<'a> {
    pub(super) model: &'a str,
    pub(super) is_stream: bool,
    pub(super) started_at: std::time::Instant,
    pub(super) request_id: Option<&'a str>,
    pub(super) request_ip: Option<&'a str>,
    /// Recorded on terminal rows only; pending snapshots never carry it.
    pub(super) reasoning_effort: Option<&'a str>,
}

pub(super) struct RequestLogSuccess<'a> {
    pub(super) usage: Option<&'a Usage>,
    pub(super) charge: ChargeComputation,
    pub(super) ttfb_ms: Option<u64>,
    pub(super) ttft_ms: Option<u64>,
    /// The accounts of a stream, to say how one without usage ended.
    pub(super) meter: Option<&'a Meter>,
    pub(super) tried_providers: Vec<TriedProvider>,
    pub(super) client_gone: bool,
    pub(super) upstream_response_model: Option<String>,
    pub(super) upstream_dispatch: Option<crate::upstream_websocket::UpstreamDispatch>,
}

pub(super) struct RequestLogStreamError<'a> {
    pub(super) ttfb_ms: Option<u64>,
    pub(super) ttft_ms: Option<u64>,
    pub(super) error: &'a ApiError,
    pub(super) tried_providers: Vec<TriedProvider>,
    pub(super) usage: Option<&'a Usage>,
}

/// What a log row says about an error that the provider or the settlement reported.
struct LoggedError<'a> {
    status: u16,
    code: &'a str,
    message: &'a str,
}

impl<'a> From<&'a ApiError> for LoggedError<'a> {
    fn from(error: &'a ApiError) -> Self {
        let details = StreamErrorDetails::of(error);
        Self {
            status: details.status().as_u16(),
            code: details
                .code
                .or(details.error_type)
                .unwrap_or("upstream_error"),
            message: error.message.as_deref().unwrap_or("upstream error"),
        }
    }
}

impl LoggedError<'_> {
    fn apply(&self, log: &mut InsertRequestLog) {
        log.error_code = Some(self.code.to_owned());
        log.error_message = Some(self.message.chars().take(4096).collect());
        log.error_http_status = Some(self.status);
    }
}

fn base_request_log(
    auth: &crate::auth::AuthResult,
    user_id: String,
    context: RequestLogContext<'_>,
) -> InsertRequestLog {
    InsertRequestLog {
        request_id: None,
        user_id,
        api_key_id: auth.api_key_id.clone(),
        model: context.model.to_string(),
        provider_id: None,
        upstream_model: None,
        upstream_response_model: None,
        channel_id: None,
        names: crate::users::RequestLogNameSnapshots {
            username: auth.username.clone(),
            api_key_name: auth.api_key_name.clone(),
            provider_name: None,
            channel_name: None,
        },
        is_stream: context.is_stream,
        input_tokens: None,
        output_tokens: None,
        cache_read_tokens: None,
        cache_creation_tokens: None,
        tool_prompt_tokens: None,
        reasoning_tokens: None,
        accepted_prediction_tokens: None,
        rejected_prediction_tokens: None,
        provider_multiplier: None,
        charge_nano_usd: None,
        status: REQUEST_LOG_STATUS_ERROR.to_string(),
        usage_breakdown_json: None,
        billing_breakdown_json: None,
        error_code: None,
        error_message: None,
        error_http_status: None,
        duration_ms: None,
        ttfb_ms: None,
        ttft_ms: None,
        request_ip: context.request_ip.map(ToOwned::to_owned),
        reasoning_effort: context.reasoning_effort.map(ToOwned::to_owned),
        tried_providers_json: None,
        request_kind: auth
            .internal_source
            .map(|source| source.request_kind().to_string()),
        effective_provider_type: None,
        affinity_hit: None,
        affinity_key_hash: None,
        affinity_target: None,
        session_affinity_value: None,
        session_ids: auth.client_session_ids.clone(),
        upstream_dispatch: None,
        created_at: request_created_at(context.started_at),
    }
}

fn apply_attempt_fields(log: &mut InsertRequestLog, attempt: &MonoizeAttempt) {
    log.provider_id = Some(attempt.provider_id.clone());
    log.upstream_model = Some(attempt.upstream_model.clone());
    log.channel_id = Some(attempt.channel_id.clone());
    log.names.provider_name = Some(attempt.provider_name.clone());
    log.names.channel_name = Some(attempt.channel_name.clone());
    log.provider_multiplier = Some(attempt.group_billing_ratio);
    log.effective_provider_type = Some(attempt.provider_type.as_str().to_owned());
    log.affinity_hit = attempt.affinity_hit;
    log.affinity_key_hash = attempt.affinity_key_hash.clone();
    log.affinity_target = attempt.affinity_target.clone();
    log.session_affinity_value = attempt.session_affinity_value.clone();
}

fn tried_providers_json(tried: &[TriedProvider]) -> Option<Value> {
    (!tried.is_empty())
        .then(|| serde_json::to_value(tried).ok())
        .flatten()
}

fn terminal_log(
    state: &AppState,
    auth: &crate::auth::AuthResult,
    attempt: Option<&MonoizeAttempt>,
    context: RequestLogContext<'_>,
) -> Option<(ClaimedRequestLogTerminal, InsertRequestLog)> {
    let user_id = auth.user_id.clone()?;
    let claim = claim_request_log_terminal(state, context.request_id)?;
    let mut log = base_request_log(auth, user_id, context);
    log.request_id = Some(claim.request_id.clone());
    log.duration_ms = Some(context.started_at.elapsed().as_millis() as u64);
    if let Some(attempt) = attempt {
        apply_attempt_fields(&mut log, attempt);
    }
    Some((claim, log))
}

fn submit_terminal_log(state: &AppState, claim: ClaimedRequestLogTerminal, log: InsertRequestLog) {
    let Some(db) = state.db.as_ref() else {
        return;
    };
    spawn_claimed_terminal_log(
        db.user_store.clone(),
        state.request_log_admissions.clone(),
        claim,
        log,
    );
}

fn broadcast_pending_snapshot(
    state: &AppState,
    auth: &crate::auth::AuthResult,
    request_id: &str,
    context: RequestLogContext<'_>,
    attempt: Option<&MonoizeAttempt>,
    usage: Option<&Usage>,
) {
    let Some(user_id) = auth.user_id.clone() else {
        return;
    };
    let mut log = base_request_log(auth, user_id, context);
    log.request_id = Some(request_id.to_string());
    log.status = crate::users::REQUEST_LOG_STATUS_PENDING.to_string();
    log.reasoning_effort = None;
    if let Some(attempt) = attempt {
        apply_attempt_fields(&mut log, attempt);
    }
    apply_usage_fields(&mut log, usage);
    state
        .pending_request_logs
        .insert(request_id.to_string(), log);
    if state.log_broadcast.receiver_count() != 0
        && let Some(entry) = state.pending_request_logs.get(request_id)
    {
        let _ = state.log_broadcast.send(vec![entry.value().clone()]);
    }
}

fn spool_admission_error(stage: &str, request_id: &str, error: impl Into<String>) -> AppError {
    let error = error.into();
    tracing::error!(
        stage,
        request_id,
        error,
        "request-log spool admission failed"
    );
    AppError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "request_log_spool_unavailable",
        "request log spool is unavailable",
    )
    .with_internal_message(error)
    .with_type("server_error")
}

pub(super) async fn insert_pending_request_log(
    state: &AppState,
    auth: &crate::auth::AuthResult,
    model: &str,
    is_stream: bool,
    request_id: Option<&str>,
    request_ip: Option<&str>,
    started_at: std::time::Instant,
) -> AppResult<Option<PendingRequestLogGuard>> {
    let Some(guard) = admit_request_log(state, auth, request_id, started_at)? else {
        return Ok(None);
    };
    broadcast_pending_snapshot(
        state,
        auth,
        &guard.request_id,
        RequestLogContext {
            model,
            is_stream,
            request_id: Some(&guard.request_id),
            request_ip,
            started_at,
            reasoning_effort: None,
        },
        None,
        None,
    );
    Ok(Some(guard))
}

/// Admits the request's terminal log without listing a pending row.
/// `update_pending_channel_info` lists it later. Until then, dropping the
/// guard writes no client-gone fallback row.
pub(super) fn admit_request_log(
    state: &AppState,
    auth: &crate::auth::AuthResult,
    request_id: Option<&str>,
    started_at: std::time::Instant,
) -> AppResult<Option<PendingRequestLogGuard>> {
    let Some(db) = state.db.as_ref() else {
        return Ok(None);
    };
    if auth.user_id.is_none() {
        return Ok(None);
    }
    let request_id = canonical_request_id(request_id).ok_or_else(|| {
        spool_admission_error(
            "request_id",
            "<missing>",
            "request id missing before request-log spool admission",
        )
    })?;
    let admission = db
        .user_store
        .reserve_terminal_request_log()
        .map_err(|error| spool_admission_error("reserve", &request_id, error))?;
    let arm_reservation = admission.clone();
    let lifecycle = publish_request_log_admission(
        &state.request_log_admissions,
        &request_id,
        admission,
        state.request_log_tasks.clone(),
    )
    .map_err(|()| {
        AppError::new(
            StatusCode::CONFLICT,
            "duplicate_request_id",
            "request_id is already active",
        )
        .with_param("request_id")
    })?;
    let mut guard = PendingRequestLogGuard {
        armed: false,
        request_id,
        lifecycle,
        user_store: db.user_store.clone(),
        started_at,
        pending_request_logs: state.pending_request_logs.clone(),
        request_log_admissions: state.request_log_admissions.clone(),
    };
    db.user_store
        .request_log_batcher
        .arm_pending(&guard.request_id, &arm_reservation)
        .map_err(|error| spool_admission_error("arm", &guard.request_id, error.to_string()))?;
    guard.armed = true;
    Ok(Some(guard))
}

pub(super) fn update_pending_channel_info(
    state: &AppState,
    auth: &crate::auth::AuthResult,
    attempt: &MonoizeAttempt,
    context: RequestLogContext<'_>,
    usage: Option<&Usage>,
) {
    let Some(request_id) = context.request_id.map(str::trim).filter(|v| !v.is_empty()) else {
        return;
    };
    broadcast_pending_snapshot(state, auth, request_id, context, Some(attempt), usage);
}

/// Shows in the list of running requests what the upstream counted so far.
pub(super) fn update_pending_usage(
    state: &AppState,
    request_id: Option<&str>,
    meter: &Meter,
    ttfb_ms: Option<u64>,
) {
    let pending = &state.pending_request_logs;
    let entry = request_id.and_then(|id| pending.get_mut(id.trim()));
    let Some(mut entry) = entry else {
        return;
    };
    apply_usage_fields(&mut entry, meter.usage.as_ref());
    entry.ttfb_ms = ttfb_ms;
    entry.ttft_ms = meter.first_token_ms;
    if state.log_broadcast.receiver_count() != 0 {
        let _ = state.log_broadcast.send(vec![entry.clone()]);
    }
}

fn warn_stream_missing_usage(log: &InsertRequestLog, meter: Option<&Meter>) {
    let (status, finish, error) = match meter.and_then(|meter| meter.ending.as_ref()) {
        Some(Ending::Done {
            status,
            finish,
            error,
        }) => (Some(status), finish.as_ref(), error.as_ref()),
        Some(Ending::Error(error)) => (None, None, Some(error)),
        None => (None, None, None),
    };
    let error = error.map(LoggedError::from);
    tracing::warn!(
        request_id = log.request_id.as_deref().unwrap_or(""),
        provider_id = log.provider_id.as_deref().unwrap_or(""),
        channel_id = log.channel_id.as_deref().unwrap_or(""),
        model = %log.model,
        upstream_model = log.upstream_model.as_deref().unwrap_or(""),
        stream_last_frame = meter.and_then(|meter| meter.last_frame.as_deref()),
        stream_status = status.map(|status| status.as_str()),
        stream_finish_reason = finish.map(|finish| finish.as_str()),
        stream_error_code = error.as_ref().map(|error| error.code),
        stream_error_http_status = error.as_ref().map(|error| error.status),
        "stream request completed without usage snapshot"
    );
}

pub(super) fn spawn_request_log(
    state: &AppState,
    auth: &crate::auth::AuthResult,
    attempt: &MonoizeAttempt,
    context: RequestLogContext<'_>,
    success: RequestLogSuccess<'_>,
) {
    if let Some(lite) = state.lite.as_ref() {
        let usage = success.usage.filter(|usage| settlement::has_counts(usage));
        let counts = usage.map(Usage::total);
        lite.log_request_summary(crate::auth::LiteRequestSummary {
            request_id: context.request_id,
            logical_model: context.model,
            upstream_model: &attempt.upstream_model,
            provider_id: &attempt.provider_id,
            channel_id: &attempt.channel_id,
            is_stream: context.is_stream,
            client_gone: success.client_gone,
            duration_ms: context.started_at.elapsed().as_millis() as u64,
            ttfb_ms: success.ttfb_ms,
            ttft_ms: success.ttft_ms,
            usage: counts.as_ref(),
            dispatch: success.upstream_dispatch,
        });
        return;
    }
    let Some((claim, mut log)) = terminal_log(state, auth, Some(attempt), context) else {
        return;
    };
    if context.is_stream && !success.usage.is_some_and(settlement::has_counts) {
        warn_stream_missing_usage(&log, success.meter);
    }
    log.status = REQUEST_LOG_STATUS_SUCCESS.to_string();
    log.charge_nano_usd = success.charge.charge_nano_usd;
    log.billing_breakdown_json = success.charge.billing_breakdown;
    log.ttfb_ms = success.ttfb_ms;
    log.ttft_ms = success.ttft_ms;
    log.tried_providers_json = tried_providers_json(&success.tried_providers);
    log.upstream_response_model = success.upstream_response_model;
    log.upstream_dispatch = success.upstream_dispatch;
    apply_usage_fields(&mut log, success.usage);
    apply_client_gone_if_needed(&mut log, success.client_gone);
    submit_terminal_log(state, claim, log);
}

fn lite_request_error<'a>(
    context: RequestLogContext<'a>,
    attempt: Option<&'a MonoizeAttempt>,
    error: LoggedError<'a>,
) -> crate::auth::LiteRequestError<'a> {
    let LoggedError {
        status,
        code,
        message,
    } = error;
    crate::auth::LiteRequestError {
        request_id: context.request_id,
        logical_model: context.model,
        provider_id: attempt.map(|a| a.provider_id.as_str()),
        channel_id: attempt.map(|a| a.channel_id.as_str()),
        is_stream: context.is_stream,
        status,
        code,
        message,
        duration_ms: context.started_at.elapsed().as_millis() as u64,
    }
}

/// Terminal `error` row; `attempt` supplies the Provider and Channel fields
/// when one was selected.
pub(super) fn spawn_request_log_error(
    state: &AppState,
    auth: &crate::auth::AuthResult,
    attempt: Option<&MonoizeAttempt>,
    context: RequestLogContext<'_>,
    error: &AppError,
    tried_providers: Vec<TriedProvider>,
) {
    let logged = LoggedError {
        status: error.status.as_u16(),
        code: &error.code,
        message: error.internal_message.as_deref().unwrap_or(&error.message),
    };
    if let Some(lite) = state.lite.as_ref() {
        lite.log_request_error(lite_request_error(context, attempt, logged));
        return;
    }
    let Some((claim, mut log)) = terminal_log(state, auth, attempt, context) else {
        return;
    };
    logged.apply(&mut log);
    if error.code == CLIENT_GONE {
        log.status = REQUEST_LOG_STATUS_CLIENT_GONE.to_string();
    }
    log.tried_providers_json = tried_providers_json(&tried_providers);
    submit_terminal_log(state, claim, log);
}

/// The request-log terminal error of a delivered response whose billing
/// settlement failed.
pub(super) fn billing_settlement_error(err: &AppError) -> ApiError {
    ApiError {
        status: Some(err.status.as_u16()),
        class: Some("billing_error".into()),
        code: Some("billing_settlement_failed".into()),
        message: Some(format!("{}: {}", err.code, err.message)),
        param: err.param.clone(),
        ..ApiError::default()
    }
}

/// Terminal row for a non-stream response that the client still receives
/// although its settlement failed. Journal replay may attach the charge later.
pub(super) fn spawn_request_log_settlement_error(
    state: &AppState,
    auth: &crate::auth::AuthResult,
    attempt: &MonoizeAttempt,
    context: RequestLogContext<'_>,
    error: &AppError,
    usage: Option<&Usage>,
    tried_providers: Vec<TriedProvider>,
) {
    tracing::error!(
        code = %error.code,
        "failed to settle delivered response billing: {}",
        error.message
    );
    let error = RequestLogStreamError {
        ttfb_ms: None,
        ttft_ms: None,
        error: &billing_settlement_error(error),
        tried_providers,
        usage,
    };
    spawn_request_log_reported_error(state, auth, attempt, context, error);
}

/// Terminal row for an error that ended an answer after it had begun.
pub(super) fn spawn_request_log_reported_error(
    state: &AppState,
    auth: &crate::auth::AuthResult,
    attempt: &MonoizeAttempt,
    context: RequestLogContext<'_>,
    error: RequestLogStreamError<'_>,
) {
    let logged = LoggedError::from(error.error);
    if let Some(lite) = state.lite.as_ref() {
        lite.log_request_error(lite_request_error(context, Some(attempt), logged));
        return;
    }
    let Some((claim, mut log)) = terminal_log(state, auth, Some(attempt), context) else {
        return;
    };
    logged.apply(&mut log);
    log.ttfb_ms = error.ttfb_ms;
    log.ttft_ms = error.ttft_ms;
    log.tried_providers_json = tried_providers_json(&error.tried_providers);
    apply_usage_fields(&mut log, error.usage);
    submit_terminal_log(state, claim, log);
}
