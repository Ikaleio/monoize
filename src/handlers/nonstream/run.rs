use super::exchange::Exchange;
use super::*;

impl<'a> NonstreamRun<'a> {
    /// Routing, balance admission, and the pending request log. Every error
    /// here precedes the first upstream attempt and logs nothing.
    pub(super) async fn admit(
        mut inputs: NonstreamRequest<'a>,
        mut req: urp::UrpRequest,
        client_session_id: Option<String>,
        strip_foreign_response: bool,
    ) -> AppResult<Self> {
        let state = inputs.state;
        let auth = inputs.auth;
        let started_at = inputs
            .task_state
            .map(AdmittedRequestTaskState::started_at)
            .unwrap_or_else(std::time::Instant::now);
        let transform_match_model = resolve_model_suffix(state, &mut req).await?;
        let logical_model = req.model.clone();
        let reasoning_effort = req.reasoning.as_ref().and_then(|r| r.effort.clone());
        let routing_stub = build_routing_stub(&req, inputs.max_multiplier);
        let mut attempts = build_monoize_attempts(state, &routing_stub, auth).await?;
        let ws_identity = super::websocket::WsIdentity::admit(
            inputs.headers.take(),
            client_session_id.as_deref(),
            &req,
            &attempts,
        );
        // Session affinity derives from the request as decoded, before media
        // routes are bound into its input nodes.
        attach_client_session_id(&mut attempts, client_session_id, Some(&req));
        bind_media_request_routes(&mut req, &mut attempts)?;
        let history_context =
            responses_history::HistoryContext::from_request(state, &req, inputs.downstream).await;
        ensure_balance_before_forward_for_attempts(state, auth, &attempts).await?;
        let pending_request_log_guard = insert_pending_request_log(
            state,
            auth,
            &logical_model,
            false,
            inputs.request_id.as_deref(),
            inputs.request_ip.as_deref(),
            started_at,
        )
        .await?;
        let pending_request_log_guard = match inputs.task_state {
            Some(task_state) => {
                task_state.retain_pending_guard(pending_request_log_guard);
                None
            }
            None => pending_request_log_guard,
        };
        let run = Self {
            inputs,
            strip_foreign_response,
            started_at,
            logical_model,
            transform_match_model,
            reasoning_effort,
            _pending_request_log_guard: pending_request_log_guard,
            // The suffix-normalized request is the pristine base every attempt
            // re-derives its transformed request from. This matters because the
            // cross-family strip runs BEFORE all transforms per attempt
            // (auto_cache_* etc. must observe the stripped request so their
            // cache breakpoints actually survive into the upstream encoding).
            original_req: PristineRequest::new(req),
            history_context,
            ws_identity,
            attempts: AttemptDriver::new(attempts),
        };
        Ok(run)
    }

    /// One upstream try on the attempt's Channel. `Err` ends the request.
    pub(super) async fn try_channel<T>(
        &mut self,
        attempt: &mut MonoizeAttempt,
        slot: AttemptPosition,
        accept: &impl Fn(
            &urp::UrpResponse,
            &str,
            &urp::wire_options::ResolvedDownstreamWire,
        ) -> AppResult<T>,
    ) -> AppResult<TryOutcome<T>> {
        if let Some(task_state) = self.inputs.task_state {
            task_state.set_attempt(attempt);
        }
        // Derive from the pristine request (pre-transforms) so that the
        // cross-family strip can run BEFORE provider, global, and API-key
        // transforms. This guarantees that transforms which inject
        // upstream-specific part-level metadata (e.g.
        // `cache_anthropic_system`, `cache_anthropic_tool_use`) survive into
        // the encoded upstream request even when the downstream and
        // upstream protocol families differ.
        let req = self.original_req.take_for_slot(slot.final_slot).await?;
        let (mut call, upstream_body) = match Box::pin(self.prepare_call(attempt, slot, req)).await
        {
            Err(error) if error.target_capability => {
                return Ok(TryOutcome::Failed {
                    error,
                    failure_class: None,
                });
            }
            other => other?,
        };
        let exchange = match Box::pin(self.send_upstream(attempt, &mut call, upstream_body)).await {
            Err(error) if error.target_capability => {
                return Ok(TryOutcome::Failed {
                    error,
                    failure_class: None,
                });
            }
            other => other?,
        };
        match exchange {
            Exchange::Reply(reply) => {
                Box::pin(self.handle_reply(attempt, call, reply, accept)).await
            }
            Exchange::CallFailed(err) => {
                Ok(Box::pin(self.handle_call_failure(attempt, call, err)).await)
            }
            Exchange::AttemptFailed(err) => {
                self.capture_failure(attempt, &mut call, &err).await;
                Ok(TryOutcome::Failed {
                    failure_class: classify_retryable_app_failure(&err),
                    error: err,
                })
            }
        }
    }

    pub(super) fn log_context(&self) -> RequestLogContext<'_> {
        RequestLogContext {
            model: &self.logical_model,
            is_stream: false,
            started_at: self.started_at,
            request_id: self.inputs.request_id.as_deref(),
            request_ip: self.inputs.request_ip.as_deref(),
            reasoning_effort: self
                .reasoning_effort
                .as_ref()
                .map(urp::ReasoningEffort::as_str),
        }
    }

    /// Ends the request with `error`: error request log, then capture persist.
    pub(super) async fn fail_request(
        &mut self,
        attempt: &MonoizeAttempt,
        error: AppError,
    ) -> AppError {
        let tried_providers = std::mem::take(&mut self.attempts.tried_providers);
        spawn_request_log_error(
            self.inputs.state,
            self.inputs.auth,
            Some(attempt),
            self.log_context(),
            &error,
            tried_providers,
        );
        self.inputs.capture.persist(None, false).await;
        error
    }

    /// RTA-8: every attempt failed or was skipped.
    pub(super) async fn finish_exhausted(mut self) -> AppError {
        let final_err = self
            .attempts
            .exhausted_error(&self.logical_model, self.inputs.downstream);
        let tried_providers = std::mem::take(&mut self.attempts.tried_providers);
        spawn_request_log_error(
            self.inputs.state,
            self.inputs.auth,
            self.attempts.last_failed_attempt.as_ref(),
            self.log_context(),
            &final_err,
            tried_providers,
        );
        self.inputs.capture.persist(None, true).await;
        final_err
    }
}
