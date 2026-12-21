use super::*;
use crate::monoize_routing::ResponsesTransport;
use crate::upstream_websocket::{History, ResponsesWsTurn, ResponsesWsTurnState, TurnOpenError};

/// A live attempt whose upstream produced its first output event (STRM-2a).
pub(super) struct LiveStream {
    pub(super) committed: CommittedUpstreamStream,
    pub(super) runtime_metrics: Arc<Mutex<StreamRuntimeMetrics>>,
    pub(super) namespace_aliases: HashMap<String, urp::ToolIdentity>,
    pub(super) responses_echo: Option<Value>,
    pub(super) estimated_input_tokens: u64,
    pub(super) mask_sensitive_info: bool,
    pub(super) is_local_warmup: bool,
    pub(super) capture: LiveCapture,
    pub(super) continuation: TryContinuation,
}

pub(super) struct LiveCapture {
    attempt_number: u32,
    pub(super) upstream_model: String,
    path: String,
    transform_chain: Value,
    request: Option<urp::UrpRequest>,
    upstream_request: Option<Value>,
    ws_state: Option<Arc<ResponsesWsTurnState>>,
}

impl LiveCapture {
    pub(super) async fn push<'c>(
        self,
        capture: &'c RequestCaptureContext,
        attempt: &MonoizeAttempt,
        logical_model: &str,
        frames: Option<&crate::request_capture::SseFrameCapture>,
        outcome: impl FnOnce() -> DumpOutcome,
    ) -> Option<&'c RequestCaptureSession> {
        let session = capture.session.as_ref()?;
        let request = self.request?;
        // A rejected incremental create may have been replayed with full input.
        let upstream_request = self
            .ws_state
            .and_then(|state| state.take_captured_upstream_request())
            .or(self.upstream_request)?;
        let frames = match frames {
            Some(frames) => Some(frames.snapshot().await),
            None => None,
        };
        let outcome = DumpOutcome {
            frames,
            ..outcome()
        };
        AttemptDump {
            attempt,
            attempt_number: self.attempt_number,
            logical_model,
            upstream_model: &self.upstream_model,
            path: &self.path,
            request: &request,
            upstream_request,
            transform_chain: self.transform_chain,
        }
        .push(session, &capture.raw_input, outcome)
        .await;
        Some(session)
    }
}

struct LiveDispatch {
    path: String,
    encoded_bytes: usize,
    capture_upstream_request: Option<Value>,
    call: Result<StreamUpstreamSource, LiveDispatchError>,
    continuation: TryContinuation,
}

enum LiveDispatchError {
    Upstream(UpstreamCallError),
    Setup(AppError),
}

/// What a live slot's upstream answered, before the pre-output window.
struct LiveStart {
    source: StreamUpstreamSource,
    decode_request: urp::stream_decode::StreamDecodeRequest,
    namespace_aliases: HashMap<String, urp::ToolIdentity>,
    responses_echo: Option<Value>,
    estimated_input_tokens: u64,
    capture: LiveCapture,
    continuation: TryContinuation,
}

struct LiveDispatchRequest<'a> {
    req: &'a urp::UrpRequest,
    image_route: OpenaiImageStreamRoute,
    upstream_body: Value,
    extra_headers: &'a [(String, String)],
    history: Option<History>,
    cached_prefix: Option<&'a crate::upstream_websocket::CachedInputPrefix>,
}

impl StreamRequest {
    fn ws_bypass_reason(
        &self,
        attempt: &MonoizeAttempt,
        upstream_body: Option<&Value>,
    ) -> Option<&'static str> {
        let options = attempt.responses;
        if attempt.websocket_supported == Some(false) {
            return Some("websocket_unsupported");
        }
        if options.transport == ResponsesTransport::Http {
            return Some("http_transport");
        }
        if self.ws_turn.is_some() {
            return None;
        }
        if options.transport != ResponsesTransport::PreferWs {
            Some("not_prefer_ws")
        } else if upstream_body
            .is_some_and(|body| body.get("background").and_then(Value::as_bool) == Some(true))
        {
            Some("background")
        } else if upstream_body
            .is_some_and(|body| body.get("conversation").is_some_and(|v| !v.is_null()))
        {
            Some("conversation")
        } else {
            None
        }
    }

    /// A handshake failure allows HTTP fallback; a failed create send does not.
    async fn open_websocket_source(
        &self,
        attempt: &mut MonoizeAttempt,
        upstream_model: &str,
        upstream_body: &mut Option<Value>,
        extra_headers: &[(String, String)],
        history: Option<History>,
    ) -> Result<Option<(StreamUpstreamSource, usize)>, String> {
        if attempt.provider_type != ProviderType::Responses {
            return Ok(None);
        }
        if let Some(reason) = self.ws_bypass_reason(attempt, upstream_body.as_ref()) {
            metrics::counter!("monoize_responses_ws_bypass_total", "reason" => reason).increment(1);
            return Ok(None);
        }
        let spool_bytes = crate::payload::ws_spool_bytes(upstream_body.as_ref().unwrap());
        if spool_bytes > 0 && !attempt.responses.pooled() && self.ws_turn.is_none() {
            metrics::counter!(
                "monoize_responses_ws_bypass_total",
                "reason" => "spooled_unpooled"
            )
            .increment(1);
            return Ok(None);
        }
        let http_turn;
        let turn = match self.ws_turn.as_ref() {
            Some(turn) => turn,
            None => {
                http_turn = ResponsesWsTurn::for_http(format!(
                    "resp_monoize_{}",
                    uuid::Uuid::new_v4().simple()
                ));
                &http_turn
            }
        };
        let target = upstream_ws_target(
            &self.state,
            attempt,
            &self.logical_model,
            upstream_model,
            extra_headers,
            self.transport_identity,
        );
        let create_body = upstream_body
            .take()
            .expect("the encoded body is present until dispatch");
        // Missing-usage billing needs expanded bytes even without a history index.
        let encoded_bytes = if spool_bytes > 0 || history.is_none() {
            crate::payload::expanded_json_len(&create_body)
        } else {
            0
        };
        if self.capture.session.is_some() {
            turn.state.enable_capture();
        }
        match crate::upstream_websocket::open_turn_source(
            turn,
            target,
            create_body,
            history,
            &self.auth,
            spool_bytes,
        )
        .await
        {
            Ok(source) => {
                remember_websocket_supported(&self.state, attempt, true).await;
                turn.state
                    .set_upstream_kind(crate::upstream_websocket::UPSTREAM_KIND_WEBSOCKET);
                Ok(Some((
                    StreamUpstreamSource::ResponsesWebSocket {
                        source: Box::new(source),
                        turn: Box::new(turn.clone()),
                    },
                    encoded_bytes,
                )))
            }
            Err(TurnOpenError::Cold(body)) => {
                *upstream_body = Some(body);
                Ok(None)
            }
            Err(TurnOpenError::Handshake { error, body }) => {
                tracing::debug!(
                    channel_id = %attempt.channel_id,
                    http_status = ?error.http_status,
                    "upstream WebSocket handshake failed; using HTTP SSE: {}",
                    error.message
                );
                // An HTTP pool miss must not disable WebSocket for the whole channel.
                if self.ws_turn.is_some() {
                    remember_websocket_supported(&self.state, attempt, false).await;
                }
                *upstream_body = Some(body);
                Ok(None)
            }
            Err(TurnOpenError::Send(err)) => {
                *upstream_body = turn.state.take_captured_upstream_request();
                Err(err)
            }
        }
    }
}

impl StreamForward {
    fn measure_ws_history(
        &self,
        attempt: &MonoizeAttempt,
        upstream_body: &Value,
        cached_prefix: Option<&crate::upstream_websocket::CachedInputPrefix>,
    ) -> (usize, Option<History>) {
        if attempt.provider_type == ProviderType::Responses
            && attempt.websocket_supported != Some(false)
            && (self.request.ws_turn.is_some()
                || attempt.responses.transport == ResponsesTransport::PreferWs)
            && (self.request.ws_turn.is_some()
                || attempt.responses.auto_prefix
                || attempt.responses.fork == Some(true))
        {
            History::measure_with_cached_prefix(
                upstream_body,
                attempt.responses.dialect,
                self.request.metadata_signature,
                cached_prefix,
            )
        } else {
            (0, None)
        }
    }

    async fn handle_live_dispatch_error(
        &mut self,
        attempt: &MonoizeAttempt,
        capture: LiveCapture,
        err: LiveDispatchError,
    ) -> SlotOutcome {
        capture
            .push(
                &self.request.capture,
                attempt,
                &self.request.logical_model,
                None,
                || DumpOutcome {
                    error: Some(match &err {
                        LiveDispatchError::Upstream(err) => call_error_json(err),
                        LiveDispatchError::Setup(err) => app_error_json(err),
                    }),
                    ..DumpOutcome::default()
                },
            )
            .await;
        match err {
            LiveDispatchError::Upstream(err) => self.record_call_failure(err).await,
            LiveDispatchError::Setup(error) => SlotOutcome::Failed {
                failure_class: None,
                error,
            },
        }
    }

    fn encode_live_body(
        &self,
        attempt: &MonoizeAttempt,
        req: &mut urp::UrpRequest,
        needs_req_input: bool,
    ) -> AppResult<(Value, Option<crate::upstream_websocket::CachedInputPrefix>)> {
        reject_untranslatable_persistent(req, attempt)?;
        let downstream = self.request.downstream;
        let echo_needs_instructions = matches!(downstream, DownstreamProtocol::Responses)
            && attempt.provider_type != ProviderType::Responses;
        let consume_input =
            self.request.capture.session.is_none() && !needs_req_input && !echo_needs_instructions;
        if attempt.provider_type == ProviderType::Responses
            && let Some(turn) = self.request.ws_turn.as_ref()
        {
            turn.state
                .set_post_transform_calls(crate::upstream_websocket::pre_strip_orphaned_calls(req));
        }
        let prefix_identity = crate::upstream_websocket::ws_turn_prefix_identity(
            self.request.transport_identity,
            self.request.ws_turn.as_ref(),
        );
        let (mut upstream_body, cached_prefix) =
            match crate::upstream_websocket::encode_responses_with_prefix_cache(
                req,
                crate::upstream_websocket::PrefixEncodeTarget {
                    auth: &self.request.auth,
                    provider_type: attempt.provider_type,
                    channel_id: &attempt.channel_id,
                    options: attempt.responses,
                    downstream,
                    transport_identity: prefix_identity,
                },
                consume_input,
                |r, consume| {
                    encode_request_for_provider_with_consume(r, attempt, downstream, consume)
                },
            ) {
                Ok(out) => out,
                Err(err) if err.target_capability => return Err(err),
                Err(err) => return Err(self.fail_request(attempt, err)),
            };
        enforce_ws_encrypted_include(
            self.request.ws_turn.as_ref(),
            attempt.provider_type,
            &mut upstream_body,
        );
        if attempt.provider_type == ProviderType::Responses
            && let Some(metadata) = self
                .request
                .ws_turn
                .as_ref()
                .and_then(|turn| turn.client_metadata.as_ref())
            && let Some(object) = upstream_body.as_object_mut()
        {
            object
                .entry("client_metadata")
                .or_insert_with(|| metadata.clone());
        }
        Ok((upstream_body, cached_prefix))
    }

    fn live_setup_failure(
        path: String,
        upstream_body: Option<Value>,
        capture_active: bool,
        error: AppError,
    ) -> LiveDispatch {
        LiveDispatch {
            path,
            encoded_bytes: 0,
            capture_upstream_request: upstream_body.filter(|_| capture_active),
            call: Err(LiveDispatchError::Setup(error)),
            continuation: TryContinuation::default(),
        }
    }

    pub(super) async fn try_live(
        &mut self,
        attempt: &mut MonoizeAttempt,
        channel_try: ChannelTry,
    ) -> AppResult<SlotOutcome> {
        let ChannelTry {
            slot,
            mut req,
            transform_chain,
        } = channel_try;
        let downstream = self.request.downstream;
        let image_route = openai_image_stream_route(attempt, &req);
        let needs_req_input = image_route == OpenaiImageStreamRoute::MultipartEdit;
        let (upstream_body, cached_prefix) =
            self.encode_live_body(attempt, &mut req, needs_req_input)?;
        let responses_echo = responses_request_echo_for_attempt(&req, attempt, downstream);
        let decode_request = build_stream_decode_request(&req);
        let namespace_aliases = tool_namespace_aliases(&req);
        let (bytes, history) =
            self.measure_ws_history(attempt, &upstream_body, cached_prefix.as_ref());
        let extra_headers = attempt_extra_headers(attempt, &upstream_body);
        // Release `req.input` before awaiting upstream dispatch/TTFT unless
        // multipart image-edit encoding or an active capture session needs it.
        if !needs_req_input {
            release_encoded_input(&mut req, &self.request.capture);
            if self.request.capture.session.is_none() {
                req.tools = None;
                req.extra_body.clear();
            }
        }
        if slot.attempt_number == 1 {
            metrics::histogram!("monoize_post_receive_prep_seconds")
                .record(self.request.started_at.elapsed().as_secs_f64());
        }
        let dispatch = self
            .dispatch_live(
                attempt,
                LiveDispatchRequest {
                    req: &req,
                    image_route,
                    upstream_body,
                    extra_headers: &extra_headers,
                    history,
                    cached_prefix: cached_prefix.as_ref(),
                },
            )
            .await?;
        let estimated_input_tokens =
            estimated_tokens_from_utf8_bytes(bytes.max(dispatch.encoded_bytes) as u64);
        let upstream_model = req.model.clone();
        let capture = LiveCapture {
            attempt_number: slot.attempt_number,
            upstream_model,
            path: dispatch.path,
            transform_chain,
            request: self.request.capture.session.is_some().then_some(req),
            upstream_request: dispatch.capture_upstream_request,
            ws_state: None,
        };
        match dispatch.call {
            Ok(source) => {
                let start = LiveStart {
                    source,
                    decode_request,
                    namespace_aliases,
                    responses_echo,
                    estimated_input_tokens,
                    capture,
                    continuation: dispatch.continuation,
                };
                self.open_live_stream(attempt, slot, start).await
            }
            Err(err) => Ok(self.handle_live_dispatch_error(attempt, capture, err).await),
        }
    }

    fn resolve_ws_http_fallback(
        &self,
        model: &str,
    ) -> Result<Option<(StreamUpstreamSource, usize)>, AppError> {
        let Some(turn) = self.request.ws_turn.as_ref() else {
            return Ok(None);
        };
        if let Some(parent) = turn.external_parent.as_deref() {
            let mut error = AppError::new(
                StatusCode::BAD_REQUEST,
                "previous_response_not_found",
                format!("Previous response with id '{parent}' not found."),
            );
            error.param = Some("previous_response_id".into());
            return Err(error);
        }
        if turn.successor.is_some() {
            return Err(AppError::new(
                StatusCode::BAD_GATEWAY,
                "steer_successor_unavailable",
                "the steering successor's upstream WebSocket session is unavailable",
            ));
        }
        if turn.warmup {
            // WS2c/WS6: a warmup never reaches an HTTP upstream.
            return Ok(Some((
                StreamUpstreamSource::LocalFrames(crate::upstream_websocket::local_warmup_frames(
                    model,
                )),
                0,
            )));
        }
        turn.state
            .set_upstream_kind(crate::upstream_websocket::UPSTREAM_KIND_HTTP);
        Ok(None)
    }

    async fn dispatch_live(
        &mut self,
        attempt: &mut MonoizeAttempt,
        dispatch_req: LiveDispatchRequest<'_>,
    ) -> AppResult<LiveDispatch> {
        let LiveDispatchRequest {
            req,
            image_route,
            upstream_body,
            extra_headers,
            history,
            cached_prefix,
        } = dispatch_req;
        let capture_active = self.request.capture.session.is_some();
        let mut upstream_body = Some(upstream_body);
        let mut websocket_source = match self
            .request
            .open_websocket_source(
                attempt,
                &req.model,
                &mut upstream_body,
                extra_headers,
                history,
            )
            .await
        {
            Ok(source) => source,
            Err(err) => {
                return Ok(Self::live_setup_failure(
                    "/v1/responses".to_string(),
                    upstream_body,
                    capture_active,
                    AppError::new(
                        StatusCode::BAD_GATEWAY,
                        "upstream_websocket_delivery_unknown",
                        err,
                    ),
                ));
            }
        };
        if websocket_source.is_none() {
            match self.resolve_ws_http_fallback(&req.model) {
                Ok(fallback) => websocket_source = fallback,
                Err(error) => {
                    return Ok(Self::live_setup_failure(
                        "/v1/responses".to_string(),
                        upstream_body,
                        capture_active,
                        error,
                    ));
                }
            }
        }
        if let Some((source, encoded_bytes)) = websocket_source {
            return Ok(LiveDispatch {
                path: "/v1/responses".to_string(),
                encoded_bytes,
                capture_upstream_request: upstream_body.filter(|_| capture_active),
                call: Ok(source),
                continuation: TryContinuation::default(),
            });
        }
        let http = match client_http_for_attempt(&self.request.state, attempt) {
            Ok(http) => http,
            Err(err) => {
                return Ok(Self::live_setup_failure(
                    upstream_path_for_model(attempt.provider_type, &req.model, true),
                    upstream_body,
                    capture_active,
                    err,
                ));
            }
        };
        let upstream_body = upstream_body
            .take()
            .expect("the encoded body is present until dispatch");
        let stored = self
            .request
            .stored_turn(attempt, &upstream_body, cached_prefix);
        let responses = attempt.provider_type == ProviderType::Responses;
        // Reference edits use JSON; inline Base64 edits use multipart.
        let mut sends = StoredSends::new(responses, stored, upstream_body);
        let stream_call = loop {
            let sent =
                call_streaming_image_capable_upstream_with_route(ImageCapableStreamRequest {
                    http: &http,
                    attempt,
                    req_attempt: req,
                    image_route,
                    upstream_body: sends.body(),
                    timeout_ms: attempt.request_timeout_ms.saturating_mul(10).max(600_000),
                    extra_headers,
                    capture_active,
                })
                .await;
            let rejected = sent
                .as_ref()
                .is_ok_and(|call| call.result.as_ref().is_err_and(rejects_stored_parent));
            if !sends.resend(rejected) {
                break sent;
            }
        };
        let continuation = sends.finish();
        let stream_call = match stream_call {
            Ok(stream_call) => stream_call,
            Err(err) if err.target_capability => return Err(err),
            Err(err) => return Err(self.fail_request(attempt, err)),
        };
        Ok(LiveDispatch {
            path: stream_call.path,
            encoded_bytes: stream_call.encoded_bytes,
            capture_upstream_request: stream_call.capture_upstream_request,
            continuation,
            call: stream_call
                .result
                .map(|resp| StreamUpstreamSource::Http(Box::new(resp)))
                .map_err(LiveDispatchError::Upstream),
        })
    }

    async fn open_live_stream(
        &mut self,
        attempt: &MonoizeAttempt,
        slot: AttemptPosition,
        start: LiveStart,
    ) -> AppResult<SlotOutcome> {
        let LiveStart {
            source,
            decode_request,
            namespace_aliases,
            responses_echo,
            estimated_input_tokens,
            mut capture,
            mut continuation,
        } = start;
        let downstream = self.request.downstream;
        let ws_state = match &source {
            StreamUpstreamSource::ResponsesWebSocket { turn, .. } => Some(turn.state.clone()),
            _ => None,
        };
        if capture.request.is_some() {
            capture.ws_state.clone_from(&ws_state);
        }
        let is_local_warmup = matches!(&source, StreamUpstreamSource::LocalFrames(_));
        // FP4h: an HTTP attempt is accepted by its 2xx headers; a WebSocket
        // attempt only by its first non-control frame.
        let upstream_response = if let StreamUpstreamSource::Http(upstream_resp) = &source {
            self.request
                .commit
                .accept(if downstream.is_same_family(attempt.provider_type) {
                    upstream::forwarded_response_headers(upstream_resp.headers())
                } else {
                    Vec::new()
                });
            upstream::FailureResponse::from_http(upstream_resp)
        } else {
            upstream::FailureResponse::default()
        };
        // XTRA-5b: request-envelope members never cross families.
        let pending_request_envelope_extra = self
            .request
            .pending_request_envelope_extra
            .as_ref()
            .filter(|_| downstream.is_same_family(attempt.provider_type))
            .cloned();
        let runtime_metrics = Arc::new(Mutex::new(StreamRuntimeMetrics {
            terminal: StreamTerminalDiagnostics {
                upstream_response,
                ..Default::default()
            },
            ..Default::default()
        }));
        let stream_idle_timeout_ms = attempt.runtime().stream_idle_timeout_ms.max(1);
        let mask_sensitive_info = self.request.mask_sensitive_info().await;
        let decoder = StreamDecoder {
            decode_request,
            pending_request_envelope_extra,
            provider_type: attempt.provider_type,
            started_at: self.request.started_at,
            runtime_metrics: runtime_metrics.clone(),
            idle_timeout_ms: stream_idle_timeout_ms,
            chat_wire_paths: attempt.chat_wire_paths(),
        };
        let upstream_stream = decoder.open(source);
        let committed = match probe_stream_first_output(
            upstream_stream,
            &runtime_metrics,
            &self.request.commit,
            upstream_response.retry_after_seconds(),
        )
        .await
        {
            Ok(committed) => committed,
            Err(failure) => {
                self.capture_pre_output_failure(attempt, slot, capture, &failure.error)
                    .await;
                if self.should_abort_ws_pre_output(ws_state.as_deref(), &failure.error) {
                    return Err(self.fail_request(attempt, failure.error));
                }
                return Ok(SlotOutcome::Failed {
                    error: failure.error,
                    failure_class: failure.failure_class,
                });
            }
        };
        self.original_req.clear();
        if !is_local_warmup {
            // Only the winning attempt may contribute timing to this downstream turn.
            if let Some(turn) = &self.request.ws_turn
                && let Some(timing) = &turn.state.timing
            {
                timing.record(
                    self.request.started_at,
                    runtime_metrics.lock().await.ttfb_ms,
                );
            }
            self.record_live_stream_commit(attempt).await;
        }
        // A WebSocket turn replays its input only before the first output.
        if let Some(state) = &ws_state {
            continuation.dispatch = state.dispatch();
        }
        Ok(SlotOutcome::Live(Box::new(LiveStream {
            committed,
            runtime_metrics,
            namespace_aliases,
            responses_echo,
            estimated_input_tokens,
            mask_sensitive_info,
            is_local_warmup,
            capture,
            continuation,
        })))
    }

    fn should_abort_ws_pre_output(
        &self,
        ws_state: Option<&ResponsesWsTurnState>,
        error: &AppError,
    ) -> bool {
        let Some(state) = ws_state else {
            return false;
        };
        let retryable_ws_error = error.reported_error.is_reported()
            || matches!(
                error.code.as_str(),
                "upstream_websocket_handshake_failed" | "upstream_websocket_encode_failed"
            );
        !state.take_create_rejection()
            || !retryable_ws_error
            || self.request.commit.downstream_gone()
            || self.request.ws_turn.as_ref().is_some_and(|turn| {
                turn.is_disconnected()
                    || *turn.control.borrow()
                        != crate::upstream_websocket::ResponsesWsControl::Running
            })
    }

    async fn record_live_stream_commit(&self, attempt: &MonoizeAttempt) {
        update_pending_channel_info(
            &self.request.state,
            &self.request.auth,
            attempt,
            self.request.log_context(),
        )
        .await;
        mark_channel_success(&self.request.state, attempt).await;
    }

    async fn capture_pre_output_failure(
        &self,
        attempt: &MonoizeAttempt,
        slot: AttemptPosition,
        capture: LiveCapture,
        error: &AppError,
    ) {
        tracing::warn!(
            attempt_number = slot.attempt_number,
            channel_id = %attempt.channel_id,
            code = %error.code,
            "upstream stream failed before its first output event: {}",
            error.message
        );
        capture
            .push(
                &self.request.capture,
                attempt,
                &self.request.logical_model,
                None,
                || DumpOutcome {
                    error: Some(app_error_json(error)),
                    ..DumpOutcome::default()
                },
            )
            .await;
    }
}
