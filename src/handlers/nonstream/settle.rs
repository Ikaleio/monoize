use super::*;

impl NonstreamRun<'_> {
    /// Settles a decoded response: MP-F3 gate, Channel success, the PIPE-1
    /// response phase, then billing and the success records. `Err` ends the
    /// request.
    pub(super) async fn settle<T>(
        &mut self,
        attempt: &MonoizeAttempt,
        mut call: AttemptCall,
        mut resp: urp::UrpResponse,
        upstream_response_model: Option<String>,
        billing_fields: ResponseBillingFields,
        accept: &impl Fn(
            &urp::UrpResponse,
            &str,
            &urp::wire_options::ResolvedDownstreamWire,
        ) -> AppResult<T>,
    ) -> AppResult<Served<T>> {
        // MP-F3: a fail-closed missing-usage billable success rejects with
        // 403 before response delivery.
        if resp.usage.is_none() && missing_usage_rejects(self.inputs.auth, attempt) {
            return Err(self.fail_request(attempt, missing_usage_error()).await);
        }
        mark_channel_success(self.inputs.state, attempt).await;
        refresh_channel_affinity(self.inputs.state, attempt).await;
        record_stored_response(
            call.continuation.stored.take(),
            self.inputs.downstream,
            &resp.id,
            resp.outcome.as_ref().map(|outcome| outcome.status),
            &resp.output,
        );
        let (accepted, history) = self
            .finish_response(attempt, &mut call, &mut resp, accept)
            .await?;
        Ok(self
            .record_success(
                attempt,
                Served {
                    resp,
                    accepted,
                    forwarded_headers: call.forwarded_headers,
                },
                history,
                upstream_response_model,
                &billing_fields,
                call.continuation.dispatch,
            )
            .await)
    }

    /// PIPE-1 response phase: XTRA-5a foreign-state strip, mz2 envelopes,
    /// response transforms, Responses decoration, and the caller's `accept`.
    /// Returns the accepted value and the history context to retain.
    async fn finish_response<T>(
        &mut self,
        attempt: &MonoizeAttempt,
        call: &mut AttemptCall,
        resp: &mut urp::UrpResponse,
        accept: &impl Fn(
            &urp::UrpResponse,
            &str,
            &urp::wire_options::ResolvedDownstreamWire,
        ) -> AppResult<T>,
    ) -> AppResult<(T, Option<responses_history::HistoryContext>)> {
        let auth = self.inputs.auth;
        let downstream = self.inputs.downstream;
        let strip_foreign_response = self.strip_foreign_response;
        let foreign_extras = foreign_response_target(downstream, attempt.provider_type)
            .filter(|_| strip_foreign_response)
            .map(|target| urp::strip_foreign_response(resp, target));
        attempt.normalize_response_capabilities(resp);
        if auth.reasoning_envelope_enabled
            && let Err(error) = urp::wrap_reasoning_envelopes_in_response(
                resp,
                reasoning_envelope_provider_type(attempt.provider_type),
                &call.req.model,
            )
        {
            return Err(self
                .fail_request(attempt, reasoning_envelope_io_error(error))
                .await);
        }
        if let Err(err) = apply_attempt_response_media(
            self.inputs.state,
            attempt,
            auth,
            &self.transform_match_model,
            resp,
        )
        .await
        {
            return Err(self.fail_request(attempt, err).await);
        }
        if let Err(err) = call
            .transform_plan
            .apply_response(self.inputs.state, resp)
            .await
        {
            return Err(self.fail_request(attempt, err).await);
        }
        let history = self
            .history_context
            .take()
            .map(|history| history.with_resource_scope(media_resource_scope(attempt)));
        if let Some(history) = &history {
            history.decorate_response(resp);
        }
        if let Some(echo) = call.responses_echo.take() {
            resp.extra_body
                .insert(urp::RESPONSES_REQUEST_ECHO_EXTRA_KEY.to_string(), echo);
        }
        if strip_foreign_response {
            let mask_sensitive_info = self
                .inputs
                .state
                .monoize_runtime
                .read()
                .await
                .mask_sensitive_info;
            normalize_outcome_error(
                &mut resp.outcome,
                downstream,
                self.inputs.request_id.as_deref(),
                mask_sensitive_info,
            );
        }
        let wire =
            resolve_attempt_downstream_wire(attempt, auth, downstream, &self.transform_match_model);
        let accepted = match accept(resp, &self.logical_model, &wire) {
            Ok(accepted) => accepted,
            Err(err) => return Err(self.fail_request(attempt, err).await),
        };
        if let Some(foreign_extras) = foreign_extras {
            foreign_extras.restore(resp);
        }
        Ok((accepted, history))
    }

    /// Billing, the request log, capture persist, response history, and the
    /// SE1d headers of the serving attempt. The upstream already answered, so
    /// a settlement failure only degrades the log row, as for streams.
    async fn record_success<T>(
        &mut self,
        attempt: &MonoizeAttempt,
        mut served: Served<T>,
        history: Option<responses_history::HistoryContext>,
        upstream_response_model: Option<String>,
        billing_fields: &ResponseBillingFields,
        upstream_dispatch: Option<crate::upstream_websocket::UpstreamDispatch>,
    ) -> Served<T> {
        let state = self.inputs.state;
        let auth = self.inputs.auth;
        let charged = maybe_charge_response(
            state,
            auth,
            attempt,
            &self.logical_model,
            &served.resp,
            billing_fields,
            self.inputs.request_id.as_deref(),
        )
        .await;
        let tried_providers = std::mem::take(&mut self.attempts.tried_providers);
        match charged {
            Ok(charge) => spawn_request_log(
                state,
                auth,
                attempt,
                self.log_context(),
                RequestLogSuccess {
                    usage: served.resp.usage.clone(),
                    charge_nano_usd: charge.charge_nano_usd,
                    billing_breakdown_json: charge.billing_breakdown,
                    ttfb_ms: None,
                    ttft_ms: None,
                    stream_terminal_diagnostics: None,
                    tried_providers,
                    client_gone: self
                        .inputs
                        .task_state
                        .is_some_and(AdmittedRequestTaskState::client_gone),
                    upstream_response_model,
                    upstream_dispatch,
                },
            ),
            Err(err) => spawn_request_log_settlement_error(
                state,
                auth,
                attempt,
                self.log_context(),
                &err,
                served.resp.usage.as_ref(),
                tried_providers,
            ),
        }
        self.inputs
            .capture
            .persist(served.resp.usage.as_ref(), false)
            .await;
        if let Some(history) = history {
            history.retain_response(&served.resp).await;
        }
        if !self.inputs.downstream.is_same_family(attempt.provider_type) {
            served.forwarded_headers.clear();
        }
        served
    }
}
