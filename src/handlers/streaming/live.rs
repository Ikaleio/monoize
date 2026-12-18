use super::*;
use crate::monoize_routing::ResponsesTransport;
use crate::upstream_websocket::{History, ResponsesWsTurn};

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
}

/// RCD-D6: the request side of a live attempt's capture dump.
pub(super) struct LiveCapture {
    attempt_number: u32,
    pub(super) upstream_model: String,
    path: String,
    transform_chain: Value,
    /// The transformed request and its upstream encoding, kept only while a
    /// capture session may read them.
    request: Option<(urp::UrpRequest, Value)>,
}

impl LiveCapture {
    /// Pushes this attempt's dump while a capture session is active and
    /// returns the session that received it. `outcome` and the frame
    /// snapshot are built only for an active session.
    pub(super) async fn push<'c>(
        self,
        capture: &'c RequestCaptureContext,
        attempt: &MonoizeAttempt,
        logical_model: &str,
        frames: Option<&crate::request_capture::SseFrameCapture>,
        outcome: impl FnOnce() -> DumpOutcome,
    ) -> Option<&'c RequestCaptureSession> {
        let (Some(session), Some((request, upstream_request))) =
            (capture.session.as_ref(), self.request)
        else {
            return None;
        };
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

/// The dispatched upstream request of a live slot.
struct LiveDispatch {
    path: String,
    encoded_bytes: usize,
    /// RCD-D6/RCD-D6a capture `upstream_request`.
    capture_upstream_request: Option<Value>,
    call: Result<StreamUpstreamSource, LiveDispatchError>,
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
}

struct LiveDispatchRequest<'a> {
    req: &'a urp::UrpRequest,
    image_route: OpenaiImageStreamRoute,
    upstream_body: Value,
    extra_headers: &'a [(String, String)],
    history: Option<History>,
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
        } else if self.capture.session.is_some()
            && self.auth.request_capture_mode == crate::users::RequestCaptureMode::CaptureAll
        {
            Some("capture_all")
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

    fn build_ws_target(
        &self,
        attempt: &MonoizeAttempt,
        upstream_model: &str,
        extra_headers: &[(String, String)],
    ) -> crate::upstream_websocket::UpstreamWsTarget {
        let options = attempt.responses;
        let mut static_headers =
            Vec::with_capacity(1 + attempt.extra_headers.as_ref().map_or(0, |m| m.len()));
        static_headers.push(crate::upstream_websocket::responses_authorization_header(
            &attempt.api_key,
        ));
        if let Some(extras) = attempt.extra_headers.as_ref() {
            static_headers.extend(extras.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        let mut ws_headers = Vec::with_capacity(1 + extra_headers.len());
        ws_headers.push(crate::upstream_websocket::responses_authorization_header(
            &attempt.api_key,
        ));
        ws_headers.extend(extra_headers.iter().cloned());
        let proxy = attempt
            .proxy_url
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .or_else(|| self.state.http_clients.global_proxy_url());
        let policy = crate::upstream_websocket::policy_digest(&(
            &self.logical_model,
            attempt.provider_transforms(),
            &attempt.runtime().global_transforms,
            &attempt.extra_fields_whitelist,
            attempt.strip_cross_protocol_nested_extra,
            &attempt.channel_capability_patch,
            options,
        ));
        crate::upstream_websocket::UpstreamWsTarget {
            pool: self.state.responses_pool.clone(),
            options,
            identity: self.transport_identity,
            policy,
            provider_id: attempt.provider_id.clone(),
            base_url: attempt.upstream_base_url(),
            static_base_url: attempt.base_url.clone(),
            static_headers,
            headers: ws_headers,
            proxy,
            timeout_ms: attempt.request_timeout_ms,
            channel_id: attempt.channel_id.clone(),
            upstream_model: upstream_model.to_string(),
        }
    }

    /// WS2c/WS2h: tries the turn's upstream WebSocket for a Responses
    /// attempt. A failed handshake falls back to HTTP SSE; `Err` is a create
    /// frame that could not be sent.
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
        let target = self.build_ws_target(attempt, upstream_model, extra_headers);
        let create_body = upstream_body
            .take()
            .expect("the encoded body is present until dispatch");
        // Compute expanded input bytes before WS dispatch consumes `create_body`
        // so missing-usage billing fallback is accurate even when History::measure
        // was skipped (`prefer_ws` without `auto_prefix`/`fork`) or when the body
        // references spooled strings.
        let encoded_bytes = if spool_bytes > 0 || history.is_none() {
            crate::payload::expanded_json_len(&create_body)
        } else {
            0
        };
        match crate::upstream_websocket::open_turn_source(
            turn,
            target,
            create_body,
            history,
            &self.auth,
            self.capture
                .session
                .is_some()
                .then_some(&mut *upstream_body),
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
            Err(crate::upstream_websocket::TurnOpenError::Cold(body)) => {
                *upstream_body = Some(body);
                Ok(None)
            }
            Err(crate::upstream_websocket::TurnOpenError::Handshake { error, body }) => {
                tracing::debug!(
                    channel_id = %attempt.channel_id,
                    http_status = ?error.http_status,
                    "upstream WebSocket handshake failed; using HTTP SSE: {}",
                    error.message
                );
                // HTTP streams dial on a pool miss, and their failures only back
                // off the route. Persisting `false` would disable WebSocket for
                // every client of the Channel after one transient failure.
                if self.ws_turn.is_some() {
                    remember_websocket_supported(&self.state, attempt, false).await;
                }
                if upstream_body.is_none() {
                    *upstream_body = Some(body);
                }
                Ok(None)
            }
            Err(crate::upstream_websocket::TurnOpenError::Send(err)) => Err(err),
        }
    }
}

impl StreamForward {
    fn measure_ws_history(
        &self,
        attempt: &MonoizeAttempt,
        upstream_body: &Value,
    ) -> (usize, Option<History>) {
        if attempt.provider_type == ProviderType::Responses
            && attempt.websocket_supported != Some(false)
            && (self.request.ws_turn.is_some()
                || attempt.responses.transport == ResponsesTransport::PreferWs)
            && (self.request.ws_turn.is_some()
                || attempt.responses.auto_prefix
                || attempt.responses.fork == Some(true))
        {
            History::measure(
                upstream_body,
                attempt.responses.dialect,
                self.request.metadata_signature,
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
    ) -> AppResult<Value> {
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
        let mut upstream_body =
            match encode_request_for_provider_with_consume(req, attempt, downstream, consume_input)
            {
                Ok(body) => body,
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
        Ok(upstream_body)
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
        }
    }

    /// Live path: dispatches the slot's streaming request and waits for the
    /// upstream's first output event.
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
        let upstream_body = self.encode_live_body(attempt, &mut req, needs_req_input)?;
        let responses_echo = responses_request_echo_for_attempt(&req, attempt, downstream);
        let decode_request = build_stream_decode_request(&req);
        let namespace_aliases = tool_namespace_aliases(&req);
        attempt.session_affinity_value = resolve_session_affinity_value(attempt, &upstream_body);
        let (bytes, history) = self.measure_ws_history(attempt, &upstream_body);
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
                },
            )
            .await?;
        let estimated_input_tokens =
            estimated_tokens_from_utf8_bytes(bytes.max(dispatch.encoded_bytes) as u64);
        let upstream_model = req.model.clone();
        // FP6j-2: only a capture session reads the transformed request or its
        // encoding after dispatch; without one both are freed here, before
        // the pre-output window. RCD-D6a/OIU-E5g: a multipart edit attempt
        // records the sent form as `upstream_request`.
        let capture = LiveCapture {
            attempt_number: slot.attempt_number,
            upstream_model,
            path: dispatch.path,
            transform_chain,
            request: dispatch
                .capture_upstream_request
                .map(move |upstream| (req, upstream)),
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
                };
                self.open_live_stream(attempt, slot, start).await
            }
            Err(err) => Ok(self.handle_live_dispatch_error(attempt, capture, err).await),
        }
    }

    /// Sends the encoded request over the turn's WebSocket, as local warmup
    /// frames, or over HTTP. FP6j-2: the encoded value is released once
    /// serialized for dispatch; it stays `Some` after dispatch only for a
    /// capture session. A failed WebSocket send remains an attempt failure.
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
        if websocket_source.is_none()
            && let Some(turn) = self.request.ws_turn.as_ref()
        {
            if turn.successor.is_some() {
                return Ok(Self::live_setup_failure(
                    "/v1/responses".to_string(),
                    upstream_body,
                    capture_active,
                    AppError::new(
                        StatusCode::BAD_GATEWAY,
                        "steer_successor_unavailable",
                        "the steering successor's upstream WebSocket session is unavailable",
                    ),
                ));
            }
            if turn.warmup {
                // WS2c/WS6: a warmup never reaches an HTTP upstream.
                websocket_source = Some((
                    StreamUpstreamSource::LocalFrames(
                        crate::upstream_websocket::local_warmup_frames(&req.model),
                    ),
                    0,
                ));
            } else {
                turn.state
                    .set_upstream_kind(crate::upstream_websocket::UPSTREAM_KIND_HTTP);
            }
        }
        if let Some((source, encoded_bytes)) = websocket_source {
            return Ok(LiveDispatch {
                path: "/v1/responses".to_string(),
                encoded_bytes,
                capture_upstream_request: upstream_body.filter(|_| capture_active),
                call: Ok(source),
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
        // Reference edits use JSON; inline Base64 edits use multipart.
        let stream_call =
            match call_streaming_image_capable_upstream_with_route(ImageCapableStreamRequest {
                http: &http,
                attempt,
                req_attempt: req,
                image_route,
                upstream_body: upstream_body
                    .take()
                    .expect("the encoded body is present until dispatch"),
                timeout_ms: attempt.request_timeout_ms.saturating_mul(10).max(600_000),
                extra_headers,
                capture_active,
            })
            .await
            {
                Ok(stream_call) => stream_call,
                Err(err) if err.target_capability => return Err(err),
                Err(err) => return Err(self.fail_request(attempt, err)),
            };
        Ok(LiveDispatch {
            path: stream_call.path,
            encoded_bytes: stream_call.encoded_bytes,
            capture_upstream_request: stream_call.capture_upstream_request,
            call: stream_call
                .result
                .map(|resp| StreamUpstreamSource::Http(Box::new(resp)))
                .map_err(LiveDispatchError::Upstream),
        })
    }

    /// Starts the decoder and holds the slot open until its first output
    /// event (STRM-2a) or a pre-output failure (STRM-2b).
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
            capture,
        } = start;
        let downstream = self.request.downstream;
        let ws_state = match &source {
            StreamUpstreamSource::ResponsesWebSocket { turn, .. } => Some(turn.state.clone()),
            _ => None,
        };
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
        // First output event has committed this stream; no retry or fallback can
        // follow, so release any remaining pristine retry backup immediately.
        self.original_req.clear();
        if !is_local_warmup {
            self.record_live_stream_commit(attempt).await?;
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
        })))
    }

    fn should_abort_ws_pre_output(
        &self,
        ws_state: Option<&crate::upstream_websocket::ResponsesWsTurnState>,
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

    async fn record_live_stream_commit(&mut self, attempt: &MonoizeAttempt) -> AppResult<()> {
        if self.pending_request_log_guard.is_none()
            && self
                .request
                .ws_turn
                .as_ref()
                .is_some_and(|turn| turn.warmup)
        {
            self.pending_request_log_guard = insert_pending_request_log(
                &self.request.state,
                &self.request.auth,
                &self.request.logical_model,
                true,
                self.request.request_id.as_deref(),
                self.request.request_ip.as_deref(),
                self.request.started_at,
            )
            .await?;
        }
        update_pending_channel_info(
            &self.request.state,
            &self.request.auth,
            attempt,
            self.request.log_context(),
        )
        .await;
        mark_channel_success(&self.request.state, attempt).await;
        Ok(())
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
