use super::*;
use crate::upstream_websocket::ResponsesWsTurn;

/// Request-scoped inputs every attempt of one streaming request reads. The
/// attempt that commits moves it into its forwarding task.
pub(super) struct StreamRequest {
    pub(super) state: AppState,
    pub(super) auth: crate::auth::AuthResult,
    pub(super) downstream: DownstreamProtocol,
    pub(super) max_multiplier: Option<Multiplier>,
    pub(super) request_id: Option<String>,
    pub(super) request_ip: Option<String>,
    pub(super) capture: RequestCaptureContext,
    pub(super) ws_turn: Option<ResponsesWsTurn>,
    pub(super) transport_identity: Option<crate::keyed_hash::Digest>,
    pub(super) metadata_signature: Option<crate::keyed_hash::Digest>,
    pub(super) commit: StreamCommit,
    pub(super) started_at: std::time::Instant,
    pub(super) transform_match_model: String,
    pub(super) logical_model: String,
    downstream_model: Option<String>,
    pub(super) chat_include_usage: bool,
    pub(super) reasoning_effort: Option<urp::ReasoningEffort>,
    pub(super) pending_request_envelope_extra: Option<HashMap<String, Value>>,
}

impl StreamRequest {
    pub(super) fn downstream_model(&self) -> &str {
        self.downstream_model
            .as_deref()
            .unwrap_or(&self.logical_model)
    }

    pub(super) fn stored_turn(
        &self,
        attempt: &MonoizeAttempt,
        body: &Value,
        cached_prefix: Option<&crate::upstream_websocket::CachedInputPrefix>,
    ) -> Option<crate::upstream_websocket::StoredTurn> {
        let (transport, metadata) = (self.transport_identity, self.metadata_signature);
        measure_stored_turn(
            &self.auth,
            attempt,
            body,
            transport,
            metadata,
            cached_prefix,
        )
    }

    pub(super) fn log_context(&self) -> RequestLogContext<'_> {
        RequestLogContext {
            model: &self.logical_model,
            is_stream: true,
            started_at: self.started_at,
            request_id: self.request_id.as_deref(),
            request_ip: self.request_ip.as_deref(),
            reasoning_effort: self
                .reasoning_effort
                .as_ref()
                .map(urp::ReasoningEffort::as_str),
        }
    }

    /// Writes the stream request-log row of an attempt that failed before
    /// its forwarding task started.
    pub(super) fn log_attempt_error(
        &self,
        attempt: &MonoizeAttempt,
        error: &AppError,
        tried_providers: Vec<TriedProvider>,
    ) {
        spawn_request_log_stream_terminal_error(
            &self.state,
            &self.auth,
            attempt,
            self.log_context(),
            RequestLogStreamError {
                ttfb_ms: None,
                ttft_ms: None,
                terminal_error: stream_terminal_error_from_app(error),
                tried_providers,
                usage: None,
            },
        );
    }

    pub(super) async fn mask_sensitive_info(&self) -> bool {
        self.state.monoize_runtime.read().await.mask_sensitive_info
    }

    /// RL1h-1/WS2g: whether the real client went away. `tx` is the last
    /// sender of the downstream event channel.
    pub(super) fn downstream_closed(&self, tx: &mpsc::Sender<Event>) -> bool {
        tx.is_closed()
            || self.commit.downstream_gone()
            || self
                .ws_turn
                .as_ref()
                .is_some_and(|turn| turn.is_disconnected())
    }
}

/// Routing progress of one streaming request across its attempts.
pub(super) struct StreamForward {
    pub(super) request: StreamRequest,
    /// FP6j-2: the suffix-normalized request is the pristine base every
    /// attempt re-derives its transformed request from before transforms.
    pub(super) original_req: PristineRequest,
    pub(super) history_context: Option<responses_history::HistoryContext>,
    pub(super) pending_request_log_guard: Option<PendingRequestLogGuard>,
    pub(super) attempts: AttemptDriver,
}

/// Settings resolved once per routed attempt and shared by its channel slots.
pub(super) struct AttemptPlan {
    pub(super) transforms: transforms::TransformPlan,
    pub(super) wire: urp::wire_options::ResolvedDownstreamWire,
    requires_buffered_stream: bool,
}

/// One same-channel slot with its fully transformed request.
pub(super) struct ChannelTry {
    pub(super) slot: AttemptPosition,
    pub(super) req: urp::UrpRequest,
    pub(super) transform_chain: Value,
}

/// How one channel slot ended.
pub(super) enum SlotOutcome {
    Failed {
        error: AppError,
        failure_class: Option<RetryableFailureClass>,
    },
    Synthetic(Box<SyntheticStream>),
    Live(Box<LiveStream>),
}

enum AcceptedAttempt {
    Synthetic(MonoizeAttempt, Box<SyntheticStream>),
    Live(MonoizeAttempt, Box<LiveStream>),
}

/// RCD-D6: one attempt's capture dump. Callers build it only while a capture
/// session is active.
pub(super) struct AttemptDump<'a> {
    pub(super) attempt: &'a MonoizeAttempt,
    pub(super) attempt_number: u32,
    pub(super) logical_model: &'a str,
    pub(super) upstream_model: &'a str,
    pub(super) path: &'a str,
    pub(super) request: &'a urp::UrpRequest,
    pub(super) upstream_request: Value,
    pub(super) transform_chain: Value,
}

/// RCD-D6: the response side of one attempt's capture dump.
#[derive(Default)]
pub(super) struct DumpOutcome {
    pub(super) downstream_response: Option<Value>,
    pub(super) reconstructed: Option<Value>,
    pub(super) frames: Option<crate::request_capture::CapturedSseFrames>,
    pub(super) error: Option<Value>,
}

impl AttemptDump<'_> {
    pub(super) async fn push(
        self,
        session: &RequestCaptureSession,
        raw_input: &Value,
        outcome: DumpOutcome,
    ) {
        session
            .push_attempt(crate::request_capture::build_attempt_dump(
                crate::request_capture::AttemptDumpInput {
                    attempt_number: self.attempt_number,
                    provider_id: &self.attempt.provider_id,
                    channel_id: Some(&self.attempt.channel_id),
                    provider_type: self.attempt.provider_type,
                    logical_model: self.logical_model,
                    upstream_model: self.upstream_model,
                    upstream_path: self.path,
                    raw_input: raw_input.clone(),
                    transformed_urp_request: Some(self.request),
                    upstream_request: self.upstream_request,
                    downstream_response: outcome.downstream_response,
                    reconstructed_urp_response: outcome.reconstructed,
                    downstream_sse_frames: outcome.frames,
                    transform_chain: self.transform_chain,
                    error: outcome.error,
                },
            ))
            .await;
    }
}

/// The capture `error` of an upstream call that failed before a response body.
pub(super) fn call_error_json(err: &UpstreamCallError) -> Value {
    json!({
        "message": err.message,
        "code": err.code,
        "status": err.status.map(|status| status.as_u16()),
    })
}

/// The capture `error` of an attempt that failed with an `AppError`.
pub(super) fn app_error_json(err: &AppError) -> Value {
    json!({
        "message": err.message,
        "code": err.code,
        "status": err.status.as_u16(),
    })
}

pub(in crate::handlers) struct StreamForwardRequest {
    pub(in crate::handlers) state: AppState,
    pub(in crate::handlers) auth: crate::auth::AuthResult,
    pub(in crate::handlers) max_multiplier: Option<Multiplier>,
    pub(in crate::handlers) downstream: DownstreamProtocol,
    pub(in crate::handlers) request_id: Option<String>,
    pub(in crate::handlers) request_ip: Option<String>,
    pub(in crate::handlers) capture: RequestCaptureContext,
    pub(in crate::handlers) ws_turn: Option<ResponsesWsTurn>,
    pub(in crate::handlers) commit: StreamCommit,
    pub(in crate::handlers) received_at: std::time::Instant,
}

pub(in crate::handlers) async fn forward_stream_typed(
    inputs: StreamForwardRequest,
    mut req: urp::UrpRequest,
    headers: HeaderMap,
    tx: mpsc::Sender<Event>,
) -> Result<(), (AppError, mpsc::Sender<Event>)> {
    let StreamForwardRequest {
        state,
        auth,
        max_multiplier,
        downstream,
        request_id,
        request_ip,
        capture,
        ws_turn,
        commit,
        received_at,
    } = inputs;
    let started_at = received_at;
    let transform_match_model = match resolve_model_suffix(&state, &mut req).await {
        Ok(model) => model,
        Err(err) => return Err((err, tx)),
    };
    let request = StreamRequest {
        logical_model: req.model.clone(),
        downstream_model: req.context.downstream_model.take(),
        chat_include_usage: req
            .extra_body
            .get("stream_options")
            .and_then(|options| options.get("include_usage"))
            .and_then(Value::as_bool)
            == Some(true),
        reasoning_effort: req.reasoning.as_ref().and_then(|r| r.effort.clone()),
        pending_request_envelope_extra: find_pending_request_envelope_extra(&req.input),
        state,
        auth,
        downstream,
        max_multiplier,
        request_id,
        request_ip,
        capture,
        ws_turn,
        commit,
        started_at,
        transport_identity: None,
        metadata_signature: None,
        transform_match_model,
    };
    let Some(mut forward) = (match Box::pin(StreamForward::route(request, req, headers)).await {
        Ok(forward) => forward,
        Err(err) => return Err((err, tx)),
    }) else {
        return Ok(());
    };
    while let Some(slot) = forward.attempts.next(&forward.request.state).await {
        let plan = match forward.plan_attempt(&slot.attempt) {
            Ok(plan) => plan,
            Err(err) => return Err((err, tx)),
        };
        match Box::pin(forward.run_channel(slot, &plan)).await {
            Ok(Some(AcceptedAttempt::Synthetic(attempt, stream))) => {
                Box::pin(forward.run_synthetic(attempt, plan, *stream, tx)).await;
                return Ok(());
            }
            Ok(Some(AcceptedAttempt::Live(attempt, stream))) => {
                Box::pin(forward.run_live(attempt, plan, *stream, tx)).await;
                return Ok(());
            }
            Ok(None) => {}
            Err(err) => return Err((err, tx)),
        }
    }
    Err((Box::pin(forward.exhausted()).await, tx))
}

/// WS18/WS6: pins a steering successor to its session. `Ok(false)` marks a
/// warmup that no upstream WebSocket can prepare; the handler answers it
/// locally without a request log or charge.
fn admit_ws_turn(turn: &ResponsesWsTurn, attempts: &mut Vec<MonoizeAttempt>) -> AppResult<bool> {
    if let Some((channel_id, upstream_model)) = turn.successor.as_ref() {
        attempts.retain(|attempt| {
            attempt.channel_id == *channel_id && attempt.upstream_model == *upstream_model
        });
        if attempts.is_empty() {
            return Err(AppError::new(
                StatusCode::BAD_GATEWAY,
                "steer_successor_unavailable",
                "the steering successor's upstream session is not routable",
            ));
        }
    } else if turn.warmup
        && attempts.first().is_none_or(|attempt| {
            attempt.provider_type != ProviderType::Responses
                || attempt.websocket_supported == Some(false)
                || attempt.responses.transport == crate::monoize_routing::ResponsesTransport::Http
        })
    {
        turn.state.set_local_warmup();
        return Ok(false);
    }
    Ok(true)
}

/// The attempt-specific request rewrites that precede the request transforms.
fn adapt_attempt_request(
    req: &mut urp::UrpRequest,
    attempt: &MonoizeAttempt,
    request: &StreamRequest,
) -> AppResult<()> {
    shape_request_for_attempt(req, attempt, &request.auth, request.downstream)?;
    // WS5a: the appended include is only for Responses attempts.
    if attempt.provider_type != ProviderType::Responses
        && request
            .ws_turn
            .as_ref()
            .is_some_and(|turn| turn.encrypted_include_added)
        && let Some(Value::Array(include)) = req.extra_body.get_mut("include")
    {
        include.retain(|value| value.as_str() != Some("reasoning.encrypted_content"));
        if include.is_empty() {
            req.extra_body.remove("include");
        }
    }
    Ok(())
}

impl StreamForward {
    async fn run_channel(
        &mut self,
        first_slot: AttemptSlot,
        plan: &AttemptPlan,
    ) -> AppResult<Option<AcceptedAttempt>> {
        let mut next_slot = Some(first_slot);
        while let Some(mut slot) = next_slot {
            let channel_try = self
                .prepare_channel_try(&mut slot.attempt, plan, slot.position)
                .await?;
            let result = if plan.requires_buffered_stream {
                if slot.attempt.provider_type == ProviderType::Responses
                    && slot.attempt.responses.transport
                        != crate::monoize_routing::ResponsesTransport::Http
                {
                    metrics::counter!(
                        "monoize_responses_ws_bypass_total",
                        "reason" => "buffered_stream"
                    )
                    .increment(1);
                }
                self.try_buffered(&mut slot.attempt, plan, channel_try)
                    .await
            } else {
                self.try_live(&mut slot.attempt, channel_try).await
            };
            let outcome = match result {
                Err(error) if error.target_capability => SlotOutcome::Failed {
                    error,
                    failure_class: None,
                },
                other => other?,
            };
            match outcome {
                SlotOutcome::Failed {
                    error,
                    failure_class,
                } => {
                    if error.code == "upstream_websocket_delivery_unknown"
                        || error.code == "steer_successor_unavailable"
                    {
                        return Err(self.fail_request(&slot.attempt, error));
                    }
                    self.attempts
                        .fail(&self.request.state, slot, &error, failure_class)
                        .await;
                    next_slot = self.attempts.next_retry(&self.request.state).await;
                }
                SlotOutcome::Synthetic(stream) => {
                    return Ok(Some(AcceptedAttempt::Synthetic(slot.attempt, stream)));
                }
                SlotOutcome::Live(stream) => {
                    return Ok(Some(AcceptedAttempt::Live(slot.attempt, stream)));
                }
            }
        }
        Ok(None)
    }

    /// Builds the attempt list and admits the request (balance, pending
    /// request log). `None` is a WS6 warmup the handler answers locally.
    async fn route(
        mut request: StreamRequest,
        mut req: urp::UrpRequest,
        headers: HeaderMap,
    ) -> AppResult<Option<Self>> {
        let mut routing_stub = build_routing_stub(&req, request.max_multiplier);
        routing_stub.responses_ws_policy = responses_ws_route_policy(request.ws_turn.as_ref());
        let mut attempts =
            build_monoize_attempts(&request.state, &routing_stub, &request.auth).await?;
        // Session affinity derives from the request as decoded, before media
        // routes are bound into its input nodes.
        let client_session_id = extract_client_session_id(&headers);
        request.metadata_signature = crate::upstream_websocket::metadata_signature(&req.extra_body);
        if attempts
            .iter()
            .any(|a| a.responses.pooled() || a.responses.store_continuation)
        {
            request.transport_identity = crate::upstream_websocket::transport_identity(
                &headers,
                client_session_id.as_deref(),
                &req.extra_body,
                req.user.as_deref(),
            );
        }
        drop(headers);
        attach_client_session_id(&mut attempts, client_session_id, Some(&req));
        if let Some(turn) = request.ws_turn.as_ref()
            && !admit_ws_turn(turn, &mut attempts)?
        {
            return Ok(None);
        }
        bind_media_request_routes(&mut req, &mut attempts)?;
        let history_context = responses_history::HistoryContext::from_request(
            &request.state,
            &req,
            request.downstream,
        )
        .await;
        ensure_balance_before_forward_for_attempts(&request.state, &request.auth, &attempts)
            .await?;
        let pending_request_log_guard = if request.ws_turn.as_ref().is_some_and(|turn| turn.warmup)
        {
            // WS6: a warmup lists its pending row only once an upstream
            // attempt commits, and a LocalFrames fallback revokes the
            // admission. Admitting here still lets upstream failures write
            // their error row.
            admit_request_log(
                &request.state,
                &request.auth,
                request.request_id.as_deref(),
                request.started_at,
            )?
        } else {
            insert_pending_request_log(
                &request.state,
                &request.auth,
                &request.logical_model,
                true,
                request.request_id.as_deref(),
                request.request_ip.as_deref(),
                request.started_at,
            )
            .await?
        };
        let forward = Self {
            request,
            original_req: PristineRequest::new(req),
            history_context,
            pending_request_log_guard,
            attempts: AttemptDriver::new(attempts),
        };
        Ok(Some(forward))
    }

    fn plan_attempt(&self, attempt: &MonoizeAttempt) -> AppResult<AttemptPlan> {
        let request = &self.request;
        let transforms = resolve_transform_plan(
            &request.state,
            attempt,
            &attempt.runtime().global_transforms,
            &request.auth,
            &request.transform_match_model,
        )
        .map_err(|err| self.fail_request(attempt, err))?;
        let wire = resolve_attempt_downstream_wire(
            attempt,
            &request.auth,
            request.downstream,
            &request.transform_match_model,
        );
        let requires_buffered_stream = (attempt.requires_buffered_response_stream(request.downstream)
            || attempt.provider_type == ProviderType::Replicate)
            // WS6/WS18: warmups and steering successors never make an HTTP call.
            && !request
                .ws_turn
                .as_ref()
                .is_some_and(|turn| turn.warmup || turn.successor.is_some());
        if requires_buffered_stream && let Some(turn) = request.ws_turn.as_ref() {
            turn.state
                .set_upstream_kind(crate::upstream_websocket::UPSTREAM_KIND_HTTP);
        }
        Ok(AttemptPlan {
            transforms,
            wire,
            requires_buffered_stream,
        })
    }

    /// Derives the slot's request from the pristine request (pre-transforms)
    /// so that the cross-family strip runs BEFORE provider, global, and
    /// API-key transforms (PIPE-1).
    async fn prepare_channel_try(
        &mut self,
        attempt: &mut MonoizeAttempt,
        plan: &AttemptPlan,
        slot: AttemptPosition,
    ) -> AppResult<ChannelTry> {
        let mut req = self.original_req.take_for_slot(slot.final_slot).await?;
        let request = &self.request;
        adapt_attempt_request(&mut req, attempt, request)
            .map_err(|err| self.fail_request(attempt, err))?;
        plan.transforms
            .apply_request(&request.state, &mut req)
            .await
            .map_err(|err| self.fail_request(attempt, err))?;
        apply_provider_request_media(
            &request.state,
            attempt,
            &request.transform_match_model,
            &mut req,
        )
        .await
        .map_err(|err| self.fail_request(attempt, err))?;
        attempt
            .normalize_request_capabilities(&mut req)
            .map_err(|err| self.fail_request(attempt, err))?;
        strip_monoize_context(&mut req);
        attempt.capture_price_options(&req);
        let transform_chain = if request.capture.session.is_some() {
            crate::request_capture::build_transform_chain(&plan.transforms)
        } else {
            Value::Null
        };
        Ok(ChannelTry {
            slot,
            req,
            transform_chain,
        })
    }

    /// Logs an error that ends the request before any forwarding task starts.
    pub(super) fn fail_request(&self, attempt: &MonoizeAttempt, err: AppError) -> AppError {
        self.request
            .log_attempt_error(attempt, &err, self.attempts.tried_providers.clone());
        err
    }

    /// Records an upstream call that failed before any response body.
    pub(super) async fn record_call_failure(&self, err: UpstreamCallError) -> SlotOutcome {
        let passive_failure_class = classify_retryable_failure(&err);
        let mask_sensitive_info = self.request.mask_sensitive_info().await;
        let app_err = upstream_error_to_app(err, mask_sensitive_info);
        SlotOutcome::Failed {
            error: app_err,
            failure_class: passive_failure_class,
        }
    }

    /// Every attempt failed: logs the exhausted error and persists the capture.
    async fn exhausted(self) -> AppError {
        let request = self.request;
        let final_err = self
            .attempts
            .exhausted_error(&request.logical_model, request.downstream);
        if let Some(attempt) = self.attempts.last_failed_attempt {
            spawn_request_log_stream_terminal_error(
                &request.state,
                &request.auth,
                &attempt,
                request.log_context(),
                RequestLogStreamError {
                    ttfb_ms: None,
                    ttft_ms: None,
                    terminal_error: stream_terminal_error_from_app(&final_err),
                    tried_providers: self.attempts.tried_providers,
                    usage: None,
                },
            );
        } else {
            spawn_request_log_error(
                &request.state,
                &request.auth,
                None,
                request.log_context(),
                &final_err,
                self.attempts.tried_providers,
            );
        }
        request.capture.persist(None, true).await;
        final_err
    }
}
