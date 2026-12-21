//! WS2c: Responses `prefer_ws` tries of non-stream requests. A try runs on the
//! shared upstream WebSocket pool, with automatic prefix continuation, and its
//! events are collected into one reply.

use super::exchange::{
    CollectedReply, CollectedUpstreamError, Exchange, Reply, collect_event_stream,
};
use super::*;
use crate::monoize_routing::ResponsesTransport;
use crate::upstream_websocket::{
    History, ResponsesWsTurn, ResponsesWsTurnSource, ResponsesWsTurnState, TurnOpenError,
    UpstreamWsTarget,
};
use crate::urp::stream_decode::{StreamDecodeRequest, UpstreamEventStream};

/// The advisory session hint and stateful metadata. Admission reads them from
/// the request as decoded, before request transforms rewrite its extensions.
#[derive(Default)]
pub(super) struct WsIdentity {
    pub(super) transport: Option<crate::keyed_hash::Digest>,
    metadata: Option<crate::keyed_hash::Digest>,
}

impl WsIdentity {
    pub(super) fn admit(
        headers: Option<HeaderMap>,
        session: Option<&str>,
        req: &urp::UrpRequest,
        attempts: &[MonoizeAttempt],
    ) -> Self {
        if !attempts.iter().any(|attempt| {
            attempt.provider_type == ProviderType::Responses
                && (attempt.responses.store_continuation
                    || (attempt.responses.transport == ResponsesTransport::PreferWs
                        && attempt.websocket_supported != Some(false)))
        }) {
            return Self::default();
        }
        Self {
            transport: crate::upstream_websocket::transport_identity(
                &headers.unwrap_or_default(),
                session,
                &req.extra_body,
                req.user.as_deref(),
            ),
            metadata: crate::upstream_websocket::metadata_signature(&req.extra_body),
        }
    }

    /// HTTP stored parents use the same advisory hint as WebSocket parents.
    pub(super) fn stored_turn(
        &self,
        auth: &crate::auth::AuthResult,
        attempt: &MonoizeAttempt,
        body: &Value,
        cached_prefix: Option<&crate::upstream_websocket::CachedInputPrefix>,
    ) -> Option<crate::upstream_websocket::StoredTurn> {
        measure_stored_turn(
            auth,
            attempt,
            body,
            self.transport,
            self.metadata,
            cached_prefix,
        )
    }
}

/// How a WebSocket try ended.
pub(super) enum WebsocketSend {
    /// The upstream session took the turn; its reply or failure.
    Done(Box<Exchange>),
    /// No upstream session took the turn. The untouched encoded body goes
    /// over HTTP.
    Fallback(Value),
}

pub(in crate::handlers) fn continuation_policy(
    attempt: &MonoizeAttempt,
    logical_model: &str,
) -> crate::keyed_hash::Digest {
    crate::upstream_websocket::policy_digest(&(
        logical_model,
        attempt.provider_transforms(),
        &attempt.runtime().global_transforms,
        &attempt.extra_fields_whitelist,
        attempt.strip_cross_protocol_nested_extra,
        &attempt.channel_capability_patch,
        attempt.responses,
    ))
}

/// The client transport identity is a hint, separate from the pool policy.
pub(in crate::handlers) fn upstream_ws_target(
    state: &AppState,
    attempt: &MonoizeAttempt,
    logical_model: &str,
    upstream_model: &str,
    extra_headers: &[(String, String)],
    identity: Option<crate::keyed_hash::Digest>,
) -> UpstreamWsTarget {
    let mut options = attempt.responses;
    let (static_headers, has_dynamic) =
        resolve_static_ws_extra_headers(attempt.extra_headers.as_ref(), &attempt.api_key);
    let mut headers = Vec::with_capacity(1 + extra_headers.len());
    if !extra_headers
        .iter()
        .any(|(key, _)| key.eq_ignore_ascii_case("authorization"))
    {
        headers.push(crate::upstream_websocket::responses_authorization_header(
            &attempt.api_key,
        ));
    }
    headers.extend(
        extra_headers
            .iter()
            .filter(|(name, value)| !value.is_empty() || !upstream::has_transport_default(name))
            .cloned(),
    );
    // A socket prewarmed with only static headers cannot carry this handshake.
    if has_dynamic {
        options.min_warm_connections = 0;
    }
    let proxy = attempt
        .proxy_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .or_else(|| state.http_clients.global_proxy_url());
    let policy = continuation_policy(attempt, logical_model);
    UpstreamWsTarget {
        pool: state.responses_pool.clone(),
        options,
        identity,
        policy,
        provider_id: attempt.provider_id.clone(),
        base_url: attempt.upstream_base_url(),
        static_base_url: attempt.base_url.clone(),
        static_headers,
        headers,
        proxy,
        timeout_ms: attempt.request_timeout_ms,
        channel_id: attempt.channel_id.clone(),
        upstream_model: upstream_model.to_string(),
    }
}

impl NonstreamRun<'_> {
    /// WS2c: whether a try dispatches over the upstream WebSocket pool. Each
    /// Responses attempt that bypasses the pool counts under its reason.
    pub(super) fn selects_websocket(&self, attempt: &MonoizeAttempt, body: &Value) -> bool {
        if attempt.provider_type != ProviderType::Responses {
            return false;
        }
        let transport = attempt.responses.transport;
        let reason = if attempt.websocket_supported == Some(false) {
            "websocket_unsupported"
        } else if transport == ResponsesTransport::Http {
            "http_transport"
        } else if transport != ResponsesTransport::PreferWs {
            "not_prefer_ws"
        } else if body.get("background").and_then(Value::as_bool) == Some(true) {
            "background"
        } else if body
            .get("conversation")
            .is_some_and(|value| !value.is_null())
        {
            "conversation"
        } else {
            return true;
        };
        metrics::counter!("monoize_responses_ws_bypass_total", "reason" => reason).increment(1);
        false
    }

    /// WS2c: sends the try over the upstream WebSocket pool and collects its
    /// reply. A cold pool or a failed handshake returns the untouched body for
    /// HTTP. `Err` ends the request.
    pub(super) async fn send_websocket(
        &mut self,
        attempt: &mut MonoizeAttempt,
        call: &mut AttemptCall,
        upstream_body: Value,
    ) -> AppResult<WebsocketSend> {
        let options = attempt.responses;
        // WS2h: only automatic prefix reuse and forks read the history index.
        let history = (options.auto_prefix || options.fork == Some(true))
            .then(|| {
                History::measure_with_cached_prefix(
                    &upstream_body,
                    options.dialect,
                    self.ws_identity.metadata,
                    call.cached_ws_prefix.as_ref(),
                )
                .1
            })
            .flatten();
        let spool_bytes = crate::payload::ws_spool_bytes(&upstream_body);
        let extra_headers = attempt_extra_headers(attempt, &upstream_body);
        let target = upstream_ws_target(
            self.inputs.state,
            attempt,
            &self.logical_model,
            &call.req.model,
            &extra_headers,
            self.ws_identity.transport,
        );
        let decode_request = build_stream_decode_request(&call.req);
        let pending_request_envelope_extra = find_pending_request_envelope_extra(&call.req.input);
        let turn =
            ResponsesWsTurn::for_http(format!("resp_monoize_{}", uuid::Uuid::new_v4().simple()));
        let prepared_after = self.started_at.elapsed();
        if self.inputs.capture.session.is_some() {
            turn.state.enable_capture();
        }
        let source = match crate::upstream_websocket::open_turn_source(
            &turn,
            target,
            upstream_body,
            history,
            self.inputs.auth,
            spool_bytes,
        )
        .await
        {
            Ok(source) => source,
            Err(TurnOpenError::Cold(body)) => return Ok(WebsocketSend::Fallback(body)),
            Err(TurnOpenError::Handshake { error, body }) => {
                // HTTP dials on a pool miss too. One failed handshake must not
                // disable WebSocket for every client of the Channel.
                tracing::debug!(
                    channel_id = %attempt.channel_id,
                    http_status = ?error.http_status,
                    "upstream WebSocket handshake failed; using HTTP: {}",
                    error.message
                );
                return Ok(WebsocketSend::Fallback(body));
            }
            Err(TurnOpenError::Send(message)) => {
                call.capture_upstream_request = turn.state.take_captured_upstream_request();
                let error = AppError::new(
                    StatusCode::BAD_GATEWAY,
                    "upstream_websocket_delivery_unknown",
                    message,
                );
                self.capture_failure(attempt, call, &error).await;
                return Err(self.fail_request(attempt, error).await);
            }
        };
        if call.slot.attempt_number == 1 {
            metrics::histogram!("monoize_post_receive_prep_seconds")
                .record(prepared_after.as_secs_f64());
        }
        remember_websocket_supported(self.inputs.state, attempt, true).await;
        release_encoded_input(&mut call.req, &self.inputs.capture);
        let turn_state = turn.state.clone();
        let collected = self
            .collect_websocket(
                attempt,
                source,
                turn,
                decode_request,
                pending_request_envelope_extra,
            )
            .await;
        call.continuation.dispatch = turn_state.dispatch();
        if self.inputs.capture.session.is_some() {
            call.capture_upstream_request = turn_state.take_captured_upstream_request();
        }
        let error = match collected {
            Ok(collected) => {
                return Ok(WebsocketSend::Done(Box::new(Exchange::Reply(
                    Reply::collected(collected),
                ))));
            }
            Err(CollectedUpstreamError::Internal(error)) => error,
            Err(CollectedUpstreamError::Upstream(error)) => {
                if self.websocket_failure_retries(&turn_state, &error) {
                    return Ok(WebsocketSend::Done(Box::new(Exchange::AttemptFailed(
                        error,
                    ))));
                }
                error
            }
        };
        self.capture_failure(attempt, call, &error).await;
        Err(self.fail_request(attempt, error).await)
    }

    /// Decodes the turn's upstream frames and collects its terminal response.
    async fn collect_websocket(
        &self,
        attempt: &MonoizeAttempt,
        source: ResponsesWsTurnSource,
        turn: ResponsesWsTurn,
        decode_request: StreamDecodeRequest,
        pending_request_envelope_extra: Option<HashMap<String, Value>>,
    ) -> Result<CollectedReply, CollectedUpstreamError> {
        let idle_timeout_ms = attempt.runtime().stream_idle_timeout_ms.max(1);
        let runtime_metrics = Arc::new(Mutex::new(StreamRuntimeMetrics::default()));
        let (frame_tx, frame_rx) = mpsc::channel(8);
        crate::upstream_websocket::spawn_turn_feeder(
            source,
            turn,
            frame_tx,
            idle_timeout_ms,
            self.started_at,
            runtime_metrics.clone(),
        );
        let stream = UpstreamEventStream::from_responses_ws_frames(
            &decode_request,
            pending_request_envelope_extra,
            frame_rx,
            Some(self.started_at),
            Some(runtime_metrics.clone()),
            idle_timeout_ms,
        );
        collect_event_stream(
            stream,
            &runtime_metrics,
            upstream::FailureResponse::default(),
            &self.logical_model,
        )
        .await
    }

    /// WS2c: a failed WebSocket try moves to another Channel only when the
    /// upstream rejected its create frame with a reported error. Any other
    /// failure may follow an accepted create, so the request ends.
    fn websocket_failure_retries(&self, turn: &ResponsesWsTurnState, error: &AppError) -> bool {
        let retryable = error.reported_error.is_reported()
            || matches!(
                error.code.as_str(),
                "upstream_websocket_handshake_failed" | "upstream_websocket_encode_failed"
            );
        turn.take_create_rejection()
            && retryable
            && !self
                .inputs
                .task_state
                .is_some_and(AdmittedRequestTaskState::client_gone)
    }
}
