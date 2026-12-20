use super::*;

/// A buffered attempt's decoded and transformed response, ready for replay.
pub(super) struct SyntheticStream {
    resp: urp::UrpResponse,
    forwarded_headers: crate::error::ForwardedHeaders,
    foreign_extras: Option<urp::ForeignResponseExtras>,
    responses_echo: Option<Value>,
    upstream_response_model: Option<String>,
    billing_fields: ResponseBillingFields,
    mask_sensitive_info: bool,
}

/// The slot-specific parts of a buffered attempt's capture dump.
struct BufferedDump<'a> {
    attempt_number: u32,
    path: &'a str,
    transform_chain: Value,
}

impl<'a> BufferedDump<'a> {
    fn attempt_dump(
        &self,
        attempt: &'a MonoizeAttempt,
        request: &'a StreamRequest,
        nonstream_req: &'a urp::UrpRequest,
        upstream_request: Value,
    ) -> AttemptDump<'a> {
        AttemptDump {
            attempt,
            attempt_number: self.attempt_number,
            logical_model: &request.logical_model,
            upstream_model: &nonstream_req.model,
            path: self.path,
            request: nonstream_req,
            upstream_request,
            transform_chain: self.transform_chain.clone(),
        }
    }
}

/// The upstream reply of a buffered slot and the request that produced it.
struct BufferedReply {
    req: urp::UrpRequest,
    value: Value,
    forwarded_headers: crate::error::ForwardedHeaders,
    failure_response: upstream::FailureResponse,
    responses_echo: Option<Value>,
}

impl StreamForward {
    async fn record_buffered_dump(
        &self,
        dump: &BufferedDump<'_>,
        attempt: &MonoizeAttempt,
        req: &urp::UrpRequest,
        upstream_body: Option<Value>,
        outcome: DumpOutcome,
    ) {
        if let (Some(session), Some(upstream_body)) =
            (self.request.capture.session.as_ref(), upstream_body)
        {
            dump.attempt_dump(attempt, &self.request, req, upstream_body)
                .push(session, &self.request.capture.raw_input, outcome)
                .await;
        }
    }

    async fn apply_buffered_response_transforms(
        &self,
        attempt: &MonoizeAttempt,
        plan: &AttemptPlan,
        resp: &mut urp::UrpResponse,
        req_model: &str,
    ) -> AppResult<()> {
        // Wrap newly produced encrypted reasoning payloads in mz2 envelopes
        // BEFORE response-phase transforms can alter their payload (PIPE-1d).
        if self.request.auth.reasoning_envelope_enabled
            && let Err(error) = urp::wrap_reasoning_envelopes_in_response(
                resp,
                reasoning_envelope_provider_type(attempt.provider_type),
                req_model,
            )
        {
            return Err(self
                .fail_buffered_reply(attempt, reasoning_envelope_io_error(error))
                .await);
        }
        if let Err(err) = plan
            .transforms
            .apply_response(&self.request.state, resp)
            .await
        {
            return Err(self.fail_buffered_reply(attempt, err).await);
        }
        if matches!(
            attempt.provider_type,
            ProviderType::OpenaiImage | ProviderType::OpenrouterImage
        ) && matches!(
            self.request.downstream,
            DownstreamProtocol::ChatCompletions | DownstreamProtocol::AnthropicMessages
        ) {
            convert_assistant_images_to_markdown(resp);
        }
        Ok(())
    }

    fn encode_buffered_body(
        &self,
        attempt: &MonoizeAttempt,
        req: &mut urp::UrpRequest,
    ) -> AppResult<(Value, Option<Value>)> {
        reject_untranslatable_persistent(req, attempt)?;
        let downstream = self.request.downstream;
        let echo_needs_instructions = matches!(downstream, DownstreamProtocol::Responses)
            && attempt.provider_type != ProviderType::Responses;
        let consume_input = self.request.capture.session.is_none() && !echo_needs_instructions;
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
        let responses_echo = responses_request_echo_for_attempt(req, attempt, downstream);
        release_encoded_input(req, &self.request.capture);
        Ok((upstream_body, responses_echo))
    }

    /// Buffered path: one non-stream upstream call whose response is later
    /// replayed as a synthetic stream.
    pub(super) async fn try_buffered(
        &mut self,
        attempt: &mut MonoizeAttempt,
        plan: &AttemptPlan,
        channel_try: ChannelTry,
    ) -> AppResult<SlotOutcome> {
        let ChannelTry {
            slot,
            req: mut nonstream_req,
            transform_chain,
        } = channel_try;
        // Every exit of this slot ends it, so the attempt request moves
        // instead of being copied.
        nonstream_req.stream = Some(false);
        let (upstream_body, responses_echo) =
            self.encode_buffered_body(attempt, &mut nonstream_req)?;
        attempt.session_affinity_value = resolve_session_affinity_value(attempt, &upstream_body);
        let provider = build_channel_provider_config(attempt);
        let path = upstream_path_for_model(attempt.provider_type, &nonstream_req.model, false);
        let dump = BufferedDump {
            attempt_number: slot.attempt_number,
            path: &path,
            transform_chain,
        };
        let http = match client_http_for_attempt(&self.request.state, attempt) {
            Ok(http) => http,
            Err(error) => {
                return Ok(self
                    .fail_buffered_setup(&dump, attempt, &nonstream_req, upstream_body, error)
                    .await);
            }
        };
        let mut extra_headers = attempt_extra_headers(attempt, &upstream_body);
        strip_client_wire_accept(attempt, &mut extra_headers);
        // FP6j-2: only a capture dump reads the encoded value after
        // serialization.
        let (body, capture_upstream_body) = if self.request.capture.session.is_some() {
            let body = upstream::JsonBody::new(&upstream_body);
            (body, Some(upstream_body))
        } else {
            (upstream::JsonBody::from_value(upstream_body), None)
        };
        if slot.attempt_number == 1 {
            metrics::histogram!("monoize_post_receive_prep_seconds")
                .record(self.request.started_at.elapsed().as_secs_f64());
        }
        let call = upstream::call_upstream_json_with_response_headers(
            &http,
            &provider,
            &attempt.api_key,
            &path,
            body,
            attempt.request_timeout_ms,
            &extra_headers,
        )
        .await;
        match call {
            Ok((value, forwarded_headers, failure_response)) => {
                // RCD-D10b: buffered synthetic streams keep the provider
                // payload in downstream_response.
                let outcome = DumpOutcome {
                    downstream_response: self
                        .request
                        .capture
                        .session
                        .is_some()
                        .then(|| value.clone()),
                    ..DumpOutcome::default()
                };
                self.record_buffered_dump(
                    &dump,
                    attempt,
                    &nonstream_req,
                    capture_upstream_body,
                    outcome,
                )
                .await;
                let reply = BufferedReply {
                    req: nonstream_req,
                    value,
                    forwarded_headers,
                    failure_response,
                    responses_echo,
                };
                self.accept_buffered_reply(attempt, plan, reply).await
            }
            Err(err) => {
                let outcome = DumpOutcome {
                    error: self
                        .request
                        .capture
                        .session
                        .is_some()
                        .then(|| call_error_json(&err)),
                    ..DumpOutcome::default()
                };
                self.record_buffered_dump(
                    &dump,
                    attempt,
                    &nonstream_req,
                    capture_upstream_body,
                    outcome,
                )
                .await;
                Ok(self.record_call_failure(err).await)
            }
        }
    }

    async fn fail_buffered_setup(
        &self,
        dump: &BufferedDump<'_>,
        attempt: &MonoizeAttempt,
        req: &urp::UrpRequest,
        upstream_body: Value,
        error: AppError,
    ) -> SlotOutcome {
        let outcome = DumpOutcome {
            error: Some(app_error_json(&error)),
            ..DumpOutcome::default()
        };
        self.record_buffered_dump(dump, attempt, req, Some(upstream_body), outcome)
            .await;
        SlotOutcome::Failed {
            error,
            failure_class: None,
        }
    }

    /// Decodes and transforms a buffered reply into a replayable response.
    async fn accept_buffered_reply(
        &mut self,
        attempt: &MonoizeAttempt,
        plan: &AttemptPlan,
        reply: BufferedReply,
    ) -> AppResult<SlotOutcome> {
        let BufferedReply {
            req,
            value,
            forwarded_headers,
            failure_response,
            responses_echo,
        } = reply;
        update_pending_channel_info(
            &self.request.state,
            &self.request.auth,
            attempt,
            self.request.log_context(),
        )
        .await;
        let mask_sensitive_info = self.request.mask_sensitive_info().await;
        let mut resp = match decode_response_from_provider(
            attempt.provider_type,
            &value,
            &req.model,
            mask_sensitive_info,
            &req,
            attempt.chat_wire_paths().as_ref(),
        ) {
            Ok(resp) => resp,
            Err(mut err) => {
                err.forwarded_headers = forwarded_headers;
                err.actual_upstream_status = failure_response.status();
                let passive_failure_class = classify_retryable_app_failure(&err);
                return Ok(SlotOutcome::Failed {
                    error: err,
                    failure_class: passive_failure_class,
                });
            }
        };
        // A decoded reply ends retry processing (FP6j-2).
        self.original_req.clear();
        let upstream_response_model = mismatched_upstream_response_model(&req.model, &resp.model);
        let billing_fields = ResponseBillingFields::from_json(&value);
        // MP-F3: a fail-closed missing-usage billable success rejects with 403
        // before the synthetic stream starts.
        if resp.usage.is_none() && missing_usage_rejects(&self.request.auth, attempt) {
            return Err(self
                .fail_buffered_reply(attempt, missing_usage_error())
                .await);
        }
        mark_channel_success(&self.request.state, attempt).await;
        refresh_channel_affinity(&self.request.state, attempt).await;
        let downstream = self.request.downstream;
        let foreign_extras = foreign_response_target(downstream, attempt.provider_type)
            .map(|target| urp::strip_foreign_response(&mut resp, target));
        normalize_outcome_error(
            &mut resp.outcome,
            downstream,
            self.request.request_id.as_deref(),
            mask_sensitive_info,
        );
        self.apply_buffered_response_transforms(attempt, plan, &mut resp, &req.model)
            .await?;
        // DG2a rule 2: the failed outcome settles as a served response, and the client gets its
        // DG5 error before `COMMIT`. A native finish (rule 1) replays as a stream instead.
        if matches!(downstream, DownstreamProtocol::Gemini)
            && let Some((status, message)) = urp::encode::gemini::response_failure(&resp)
        {
            let mut err = AppError::new(status, "upstream_error", message);
            if downstream.is_same_family(attempt.provider_type) {
                err.forwarded_headers = forwarded_headers;
            }
            if let Some(foreign_extras) = foreign_extras {
                foreign_extras.restore(&mut resp);
            }
            settle_replayed_response(
                &self.request,
                attempt,
                &resp,
                &billing_fields,
                std::mem::take(&mut self.attempts.tried_providers),
                self.request.commit.downstream_gone(),
                upstream_response_model,
            )
            .await;
            return Err(err);
        }
        Ok(SlotOutcome::Synthetic(Box::new(SyntheticStream {
            resp,
            forwarded_headers,
            foreign_extras,
            responses_echo,
            upstream_response_model,
            billing_fields,
            mask_sensitive_info,
        })))
    }

    /// A buffered reply that cannot be replayed ends the request. The capture
    /// persists before the error log.
    async fn fail_buffered_reply(&self, attempt: &MonoizeAttempt, err: AppError) -> AppError {
        self.request.capture.persist(None, false).await;
        self.fail_request(attempt, err)
    }

    /// Runs the synthetic replay directly on the current forwarding task.
    pub(super) async fn run_synthetic(
        self,
        attempt: MonoizeAttempt,
        plan: AttemptPlan,
        stream: SyntheticStream,
        tx: mpsc::Sender<Event>,
    ) {
        let Self {
            request,
            original_req,
            history_context,
            pending_request_log_guard,
            attempts,
        } = self;
        drop(original_req);
        let SyntheticStream {
            mut resp,
            forwarded_headers,
            foreign_extras,
            responses_echo,
            upstream_response_model,
            billing_fields,
            mask_sensitive_info,
        } = stream;
        let history = history_context
            .map(|history| history.with_resource_scope(media_resource_scope(&attempt)));
        if let Some(history) = &history {
            history.decorate_response(&mut resp);
        }
        if request.downstream.is_same_family(attempt.provider_type) {
            request.commit.accept(forwarded_headers);
        } else {
            request.commit.accept(Vec::new());
        }
        let replay = SyntheticReplay {
            request,
            attempt,
            tried_providers: attempts.tried_providers,
            pending_request_log_guard,
            history,
            sse_max_frame_length: plan.sse_max_frame_length,
            resp,
            foreign_extras,
            responses_echo,
            upstream_response_model,
            billing_fields,
            mask_sensitive_info,
        };
        drop(plan);
        replay.run(tx).await;
    }
}

/// The forwarding task of a buffered attempt.
struct SyntheticReplay {
    request: StreamRequest,
    attempt: MonoizeAttempt,
    tried_providers: Vec<TriedProvider>,
    pending_request_log_guard: Option<PendingRequestLogGuard>,
    history: Option<responses_history::HistoryContext>,
    sse_max_frame_length: Option<usize>,
    resp: urp::UrpResponse,
    foreign_extras: Option<urp::ForeignResponseExtras>,
    responses_echo: Option<Value>,
    upstream_response_model: Option<String>,
    billing_fields: ResponseBillingFields,
    mask_sensitive_info: bool,
}

impl SyntheticReplay {
    async fn run(self, tx: mpsc::Sender<Event>) {
        let Self {
            request,
            attempt,
            tried_providers,
            pending_request_log_guard: _pending_request_log_guard,
            history,
            sse_max_frame_length,
            mut resp,
            foreign_extras,
            responses_echo,
            upstream_response_model,
            billing_fields,
            mask_sensitive_info,
        } = self;
        let downstream = request.downstream;
        let tx_err = tx.clone();
        let encode_options = StreamEncodeOptions {
            logical_model: request.downstream_model().to_owned(),
            sse_max_frame_length,
            mask_sensitive_info,
            chat_include_usage: request.chat_include_usage,
            responses_request_echo: responses_echo,
            responses_codex: false,
        };
        // History retention, settlement and logging still read `resp`.
        let stream_result = replay_urp_response(downstream, resp.clone(), tx, encode_options).await;
        if let Err(err) = &stream_result {
            emit_stream_error_if_needed(
                downstream,
                err,
                request.request_id.as_deref(),
                mask_sensitive_info,
                &tx_err,
                None,
            )
            .await;
        }
        // Retained before EOF so a client chaining `previous_response_id`
        // right after EOF finds it.
        if stream_result.is_ok()
            && let Some(history) = &history
        {
            history.retain_response(&resp).await;
        }
        // Hold settlement barrier before closing downstream EOF so Turn N+1
        // observes this turn's charge commit.
        let _settling = request.state.user_store.begin_stream_settlement(
            request.auth.user_id.as_deref(),
            request.request_id.as_deref(),
        );
        // FP6j-1: dropping the last sender ends the downstream SSE before
        // settlement and logging.
        let downstream_closed = request.downstream_closed(&tx_err);
        drop(tx_err);
        if let Some(foreign_extras) = foreign_extras {
            foreign_extras.restore(&mut resp);
        }
        match stream_result {
            Ok(()) => {
                settle_replayed_response(
                    &request,
                    &attempt,
                    &resp,
                    &billing_fields,
                    tried_providers,
                    downstream_closed,
                    upstream_response_model,
                )
                .await;
            }
            Err(err) => {
                tracing::warn!("synthetic stream failed: {}", err.message);
                spawn_request_log_stream_terminal_error(
                    &request.state,
                    &request.auth,
                    &attempt,
                    request.log_context(),
                    RequestLogStreamError {
                        ttfb_ms: Some(request.started_at.elapsed().as_millis() as u64),
                        ttft_ms: None,
                        terminal_error: stream_terminal_error_from_app(&err),
                        tried_providers,
                        usage: None,
                    },
                );
                request.capture.persist(None, true).await;
            }
        }
    }
}

/// Charges a replayed response and writes its request-log row and capture.
async fn settle_replayed_response(
    request: &StreamRequest,
    attempt: &MonoizeAttempt,
    resp: &urp::UrpResponse,
    billing_fields: &ResponseBillingFields,
    tried_providers: Vec<TriedProvider>,
    downstream_closed: bool,
    upstream_response_model: Option<String>,
) {
    match maybe_charge_response(
        &request.state,
        &request.auth,
        attempt,
        &request.logical_model,
        resp,
        billing_fields,
        request.request_id.as_deref(),
    )
    .await
    {
        Ok(charge) => spawn_request_log(
            &request.state,
            &request.auth,
            attempt,
            request.log_context(),
            RequestLogSuccess {
                usage: resp.usage.clone(),
                charge_nano_usd: charge.charge_nano_usd,
                billing_breakdown_json: charge.billing_breakdown,
                ttfb_ms: Some(request.started_at.elapsed().as_millis() as u64),
                ttft_ms: None,
                stream_terminal_diagnostics: None,
                tried_providers,
                client_gone: downstream_closed,
                upstream_response_model,
                upstream_dispatch: None,
            },
        ),
        Err(err) => {
            tracing::error!(
                code = %err.code,
                "failed to settle buffered stream billing: {}",
                err.message
            );
            spawn_request_log_stream_terminal_error(
                &request.state,
                &request.auth,
                attempt,
                request.log_context(),
                RequestLogStreamError {
                    ttfb_ms: Some(request.started_at.elapsed().as_millis() as u64),
                    ttft_ms: None,
                    terminal_error: billing_settlement_error(&err),
                    tried_providers,
                    usage: resp.usage.clone(),
                },
            );
        }
    }
    request.capture.persist(resp.usage.as_ref(), false).await;
}
