use super::exchange::{Transport, upstream_route};
use super::*;

impl NonstreamRun<'_> {
    /// PIPE-1 request phase of one try: protocol shaping, request transforms,
    /// and upstream encoding. Returns the try with its encoded body; `Err`
    /// ends the request.
    pub(super) async fn prepare_call(
        &mut self,
        attempt: &mut MonoizeAttempt,
        slot: AttemptPosition,
        mut req: urp::UrpRequest,
    ) -> AppResult<(AttemptCall, Value)> {
        let auth = self.inputs.auth;
        let downstream = self.inputs.downstream;
        if let Err(err) = shape_request_for_attempt(&mut req, attempt, auth, downstream) {
            return Err(self.fail_request(attempt, err).await);
        }
        match reject_untranslatable_persistent(&req, attempt) {
            Ok(()) => {}
            Err(err) if err.target_capability => return Err(err),
            Err(err) => return Err(self.fail_request(attempt, err).await),
        }
        let transform_plan = match resolve_transform_plan(
            self.inputs.state,
            attempt,
            &attempt.runtime().global_transforms,
            auth,
            &self.transform_match_model,
        ) {
            Ok(plan) => plan,
            Err(err) => return Err(self.fail_request(attempt, err).await),
        };
        if let Err(err) = transform_plan
            .apply_request(self.inputs.state, &mut req)
            .await
        {
            return Err(self.fail_request(attempt, err).await);
        }
        if let Err(err) = apply_provider_request_media(
            self.inputs.state,
            attempt,
            &self.transform_match_model,
            &mut req,
        )
        .await
        {
            return Err(self.fail_request(attempt, err).await);
        }
        if let Err(err) = attempt.normalize_request_capabilities(&mut req) {
            return Err(self.fail_request(attempt, err).await);
        }
        strip_monoize_context(&mut req);
        attempt.capture_price_options(&req);
        let capture_transform_chain = if self.inputs.capture.session.is_some() {
            crate::request_capture::build_transform_chain(&transform_plan)
        } else {
            Value::Null
        };
        let echo_needs_instructions = matches!(downstream, DownstreamProtocol::Responses)
            && attempt.provider_type != ProviderType::Responses;
        let consume_input = self.inputs.capture.session.is_none()
            && attempt.provider_type != ProviderType::OpenaiImage
            && !echo_needs_instructions;
        let (upstream_body, cached_ws_prefix) =
            match crate::upstream_websocket::encode_responses_with_prefix_cache(
                &mut req,
                crate::upstream_websocket::PrefixEncodeTarget {
                    auth,
                    provider_type: attempt.provider_type,
                    channel_id: &attempt.channel_id,
                    options: attempt.responses,
                    downstream,
                    transport_identity: self.ws_identity.transport,
                },
                consume_input,
                |r, consume| {
                    encode_request_for_provider_with_consume(r, attempt, downstream, consume)
                },
            ) {
                Ok(out) => out,
                Err(err) if err.target_capability => return Err(err),
                Err(err) => return Err(self.fail_request(attempt, err).await),
            };
        let responses_echo = responses_request_echo_for_attempt(&req, attempt, downstream);
        let (http, path) = upstream_route(&req, attempt.provider_type);
        let transport = if self.selects_websocket(attempt, &upstream_body) {
            Transport::CollectedWebsocket(http)
        } else {
            Transport::Http(http)
        };
        let call = AttemptCall {
            slot,
            req,
            transport,
            path,
            responses_echo,
            transform_plan,
            capture_transform_chain,
            capture_upstream_request: None,
            forwarded_headers: crate::error::ForwardedHeaders::new(),
            continuation: TryContinuation::default(),
            cached_ws_prefix,
        };
        Ok((call, upstream_body))
    }
}

/// Shaping that precedes every request-phase transform: Responses tool
/// promotion, provider-item retention, the cross-family nested-extra strip,
/// Monoize context, the upstream model, and mz2 envelope unwrapping.
pub(in crate::handlers) fn shape_request_for_attempt(
    req: &mut urp::UrpRequest,
    attempt: &MonoizeAttempt,
    auth: &crate::auth::AuthResult,
    downstream: DownstreamProtocol,
) -> AppResult<()> {
    shape_upstream_request(
        req,
        attempt.provider_type,
        &attempt.upstream_model,
        attempt.strip_cross_protocol_nested_extra,
        Some(auth),
        Some(downstream),
    )
}

pub(in crate::handlers) fn shape_upstream_request(
    req: &mut urp::UrpRequest,
    provider_type: ProviderType,
    upstream_model: &str,
    strip_nested_extra: bool,
    auth: Option<&crate::auth::AuthResult>,
    downstream: Option<DownstreamProtocol>,
) -> AppResult<()> {
    if matches!(downstream, Some(DownstreamProtocol::Responses))
        || provider_type == ProviderType::Gemini
    {
        promote_responses_additional_tools(req, provider_type).map_err(|error| {
            AppError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "payload_spool_failed",
                error.to_string(),
            )
        })?;
    }
    if let Some(target_protocol) = provider_type_protocol(provider_type) {
        urp::retain_provider_items_for_protocol(&mut req.input, target_protocol);
        if target_protocol == urp::ProviderProtocol::Responses {
            urp::remove_downstream_only_reasoning_for_responses(&mut req.input);
        }
    }
    if strip_nested_extra
        && !downstream.is_some_and(|protocol| protocol.is_same_family(provider_type))
    {
        urp::strip_nested_extra_body(&mut req.input);
    }
    if let Some(auth) = auth {
        inject_monoize_context(auth, req);
    }
    upstream_model.clone_into(&mut req.model);
    // Unwrap mz2 reasoning envelopes BEFORE any request-phase transform
    // observes the request input: transforms must not see encrypted reasoning
    // replays still in `mz2.` envelope form, and they must not be allowed to
    // mutate the reasoning payload before envelope-bound provider/model checks
    // decide whether to keep or drop the replayed reasoning node for this
    // attempt.
    urp::filter_and_unwrap_reasoning_envelopes_for_upstream(
        &mut req.input,
        reasoning_envelope_provider_type(provider_type),
        &req.model,
        auth.is_some_and(|auth| auth.reasoning_envelope_enabled),
    )
    .map_err(reasoning_envelope_io_error)
}
