//! Shared attempt loop for non-streaming JSON pass-through endpoints:
//! `/v1/embeddings`, `/v1/systemone`, and `/v1/decisions`.

use super::*;
use crate::request_capture::{AttemptDumpInput, CaptureDownstreamProtocol, build_attempt_dump};

pub(super) trait JsonForwardEndpoint {
    /// Embeddings always use the same wire format. Decision requests can cross formats.
    fn same_family(&self, _provider: ProviderType) -> bool {
        true
    }

    /// Upstream path and body for one attempt.
    fn upstream_request(&self, attempt: &MonoizeAttempt) -> AppResult<(&'static str, Value)>;

    /// Billing usage read from the raw upstream body.
    fn parse_usage(&self, upstream: &Value) -> Option<urp::Usage>;

    /// Converts a successful upstream body into the downstream body. An error
    /// counts as a failure of this attempt, and the loop moves to the next one.
    fn downstream_body(&self, attempt: &MonoizeAttempt, upstream: Value) -> AppResult<Value>;
}

pub(super) struct JsonForward<'a> {
    pub state: &'a AppState,
    pub auth: &'a crate::auth::AuthResult,
    pub headers: &'a HeaderMap,
    pub logical_model: &'a str,
    pub started_at: Instant,
    pub capture: Option<(CaptureDownstreamProtocol, &'a Value)>,
}

struct JsonForwardExecution<'a> {
    context: JsonForward<'a>,
    request_id: Option<String>,
    request_ip: Option<String>,
    capture: Option<(RequestCaptureSession, &'a Value)>,
}

enum JsonAttemptResponse {
    Delivered(Response),
    Invalid(AppError),
    Failed(JsonAttemptFailure),
}

pub(super) struct JsonAttemptFailure {
    pub(super) error: AppError,
    pub(super) class: Option<RetryableFailureClass>,
}

/// Runs the balance guard, the pending request log, and the attempt loop with
/// same-Channel retries, billing, request logging, and optional capture.
pub(super) async fn forward_json_attempts(
    ctx: JsonForward<'_>,
    attempts: Vec<MonoizeAttempt>,
    endpoint: &impl JsonForwardEndpoint,
) -> AppResult<Response> {
    let request_id = extract_request_id(ctx.headers);
    let capture = if let Some((protocol, raw_input)) = ctx.capture {
        ctx.state
            .request_capture
            .maybe_start_session(
                &ctx.state.monoize_runtime,
                ctx.auth,
                request_id.clone(),
                protocol,
                false,
            )
            .await
            .map(|session| (session, raw_input))
    } else {
        None
    };
    let execution = JsonForwardExecution {
        request_id,
        request_ip: extract_client_ip(ctx.headers),
        capture,
        context: ctx,
    };
    let ctx = &execution.context;
    ensure_balance_before_forward_for_attempts(ctx.state, ctx.auth, &attempts).await?;
    let _pending_request_log_guard = insert_pending_request_log(
        ctx.state,
        ctx.auth,
        ctx.logical_model,
        false,
        execution.request_id.as_deref(),
        execution.request_ip.as_deref(),
        ctx.started_at,
    )
    .await?;
    let result = execution.run(attempts, endpoint).await;
    if let Some((session, _)) = &execution.capture {
        let usage = result.as_ref().ok().and_then(|(_, usage)| usage.as_ref());
        session.persist_with_result(usage, result.is_err()).await;
    }
    result.map(|(response, _)| response)
}

pub(super) enum JsonCallError {
    Local(AppError),
    Upstream(UpstreamCallError),
}

impl From<AppError> for JsonCallError {
    fn from(error: AppError) -> Self {
        Self::Local(error)
    }
}

impl JsonCallError {
    pub(super) async fn classify(self, state: &AppState) -> JsonAttemptFailure {
        match self {
            Self::Local(error) => JsonAttemptFailure { error, class: None },
            Self::Upstream(error) => {
                let class = classify_retryable_failure(&error);
                let mask = state.monoize_runtime.read().await.mask_sensitive_info;
                JsonAttemptFailure {
                    error: upstream_error_to_app(error, mask),
                    class,
                }
            }
        }
    }
}

/// Keep the native tree only for capture or another dispatch. Otherwise the
/// upload owns it, including any request-scoped spool references.
pub(super) async fn call_json_attempt(
    state: &AppState,
    attempt: &mut MonoizeAttempt,
    path: &str,
    body: &mut Value,
    retain_body: bool,
) -> Result<upstream::JsonResponse, JsonCallError> {
    let provider = build_channel_provider_config(attempt);
    let http = client_http_for_attempt(state, attempt)?;
    attempt.session_affinity_value = resolve_session_affinity_value(attempt, body);
    let extra_headers = build_upstream_headers(
        attempt.provider_type,
        body,
        attempt.extra_headers.as_ref(),
        Some(&attempt.client_anthropic_headers),
        attempt.session_affinity_value.as_deref(),
    );
    let encoded = if retain_body {
        upstream::JsonBody::new(body)
    } else {
        upstream::JsonBody::from_value(body.take())
    };
    upstream::call_upstream_json_with_response_headers(
        &http,
        &provider,
        &attempt.api_key,
        path,
        encoded,
        attempt.request_timeout_ms,
        &extra_headers,
    )
    .await
    .map_err(JsonCallError::Upstream)
}

pub(super) fn json_with_headers(body: Value, headers: crate::error::ForwardedHeaders) -> Response {
    let mut response = crate::payload::json_response(body);
    crate::error::append_forwarded_headers(&mut response, headers);
    response
}

impl JsonForwardExecution<'_> {
    async fn run(
        &self,
        attempts: Vec<MonoizeAttempt>,
        endpoint: &impl JsonForwardEndpoint,
    ) -> AppResult<(Response, Option<urp::Usage>)> {
        let ctx = &self.context;
        let mut driver = AttemptDriver::new(attempts);
        while let Some(mut slot) = driver.next(ctx.state).await {
            let (path, mut upstream_body) = endpoint.upstream_request(&slot.attempt)?;
            let result = call_json_attempt(
                ctx.state,
                &mut slot.attempt,
                path,
                &mut upstream_body,
                self.capture.is_some(),
            )
            .await;
            let mut usage = None;
            let mut upstream_response = None;
            let outcome = match result {
                Ok((value, mut headers, _)) => {
                    if !endpoint.same_family(slot.attempt.provider_type) {
                        headers.clear();
                    }
                    upstream_response = self.capture.as_ref().map(|_| value.clone());
                    usage = endpoint.parse_usage(&value);
                    let mut outcome = self
                        .accept(
                            &slot.attempt,
                            value,
                            usage.as_ref(),
                            endpoint,
                            &mut driver.tried_providers,
                        )
                        .await;
                    match &mut outcome {
                        Ok(JsonAttemptResponse::Delivered(response)) => {
                            crate::error::append_forwarded_headers(response, headers);
                        }
                        Ok(JsonAttemptResponse::Invalid(error)) | Err(error) => {
                            error.forwarded_headers = headers;
                        }
                        Ok(JsonAttemptResponse::Failed(_)) => {}
                    }
                    outcome
                }
                Err(error) => Ok(JsonAttemptResponse::Failed(error.classify(ctx.state).await)),
            };
            if let Some((session, raw_input)) = &self.capture {
                let error = match &outcome {
                    Ok(JsonAttemptResponse::Delivered(..)) => None,
                    Ok(JsonAttemptResponse::Failed(failure)) => Some(&failure.error),
                    Ok(JsonAttemptResponse::Invalid(error)) | Err(error) => Some(error),
                };
                session
                    .push_attempt(build_attempt_dump(AttemptDumpInput {
                        attempt_number: slot.position.attempt_number,
                        provider_id: &slot.attempt.provider_id,
                        channel_id: Some(&slot.attempt.channel_id),
                        provider_type: slot.attempt.provider_type,
                        logical_model: ctx.logical_model,
                        upstream_model: &slot.attempt.upstream_model,
                        upstream_path: path,
                        raw_input: (*raw_input).clone(),
                        transformed_urp_request: None,
                        upstream_request: upstream_body,
                        downstream_response: upstream_response,
                        reconstructed_urp_response: None,
                        downstream_sse_frames: None,
                        transform_chain: json!([]),
                        error: error.map(|error| {
                            json!({
                                "message": error.message,
                                "code": error.code,
                                "status": error.upstream_status.unwrap_or(error.status.as_u16()),
                            })
                        }),
                    }))
                    .await;
            }
            match outcome? {
                JsonAttemptResponse::Delivered(response) => return Ok((response, usage)),
                JsonAttemptResponse::Invalid(error) => {
                    driver
                        .record_terminal_failure(ctx.state, &slot, &error, None)
                        .await;
                }
                JsonAttemptResponse::Failed(failure) => {
                    driver
                        .fail(ctx.state, slot, &failure.error, failure.class)
                        .await;
                }
            }
        }
        let error = driver.exhausted_error_for(ctx.logical_model, |ty| endpoint.same_family(ty));
        spawn_request_log_error(
            ctx.state,
            ctx.auth,
            driver.last_failed_attempt.as_ref(),
            self.log_context(),
            &error,
            driver.tried_providers,
        );
        Err(error)
    }

    fn log_context(&self) -> RequestLogContext<'_> {
        RequestLogContext {
            model: self.context.logical_model,
            is_stream: false,
            started_at: self.context.started_at,
            request_id: self.request_id.as_deref(),
            request_ip: self.request_ip.as_deref(),
            reasoning_effort: None,
        }
    }

    async fn accept(
        &self,
        attempt: &MonoizeAttempt,
        value: Value,
        usage: Option<&urp::Usage>,
        endpoint: &impl JsonForwardEndpoint,
        tried: &mut Vec<TriedProvider>,
    ) -> AppResult<JsonAttemptResponse> {
        let ctx = &self.context;
        update_pending_channel_info(ctx.state, ctx.auth, attempt, self.log_context()).await;
        if usage.is_none() && missing_usage_rejects(ctx.auth, attempt) {
            let error = missing_usage_error();
            spawn_request_log_error(
                ctx.state,
                ctx.auth,
                Some(attempt),
                self.log_context(),
                &error,
                std::mem::take(tried),
            );
            return Err(error);
        }
        let upstream_response_model = mismatched_upstream_response_model(
            &attempt.upstream_model,
            value.get("model").and_then(Value::as_str).unwrap_or(""),
        );
        let response_billing_fields = ResponseBillingFields::from_json(&value);
        let body = match endpoint.downstream_body(attempt, value) {
            Ok(body) => body,
            Err(error) => return Ok(JsonAttemptResponse::Invalid(error)),
        };
        mark_channel_success(ctx.state, attempt).await;
        refresh_channel_affinity(ctx.state, attempt).await;
        let settled_usage = match usage {
            Some(usage) => crate::settlement::SettledUsage::Reported(usage),
            None => crate::settlement::SettledUsage::MissingFree,
        };
        let charge = match maybe_charge_settled(
            ctx.state,
            ctx.auth,
            attempt,
            ctx.logical_model,
            SettlementRequest {
                usage: settled_usage,
                output: None,
                response_service_tier: response_billing_fields.service_tier.as_deref(),
                inference_geo: response_billing_fields.inference_geo.as_deref(),
            },
            self.request_id.as_deref(),
        )
        .await
        {
            Ok(charge) => charge,
            Err(error) => {
                spawn_request_log_error(
                    ctx.state,
                    ctx.auth,
                    Some(attempt),
                    self.log_context(),
                    &error,
                    std::mem::take(tried),
                );
                return Err(error);
            }
        };
        spawn_request_log(
            ctx.state,
            ctx.auth,
            attempt,
            self.log_context(),
            RequestLogSuccess {
                usage: usage.cloned(),
                charge_nano_usd: charge.charge_nano_usd,
                billing_breakdown_json: charge.billing_breakdown,
                ttfb_ms: None,
                stream_terminal_diagnostics: None,
                tried_providers: std::mem::take(tried),
                client_gone: false,
                upstream_response_model,
            },
        );
        Ok(JsonAttemptResponse::Delivered(
            crate::payload::json_response(body),
        ))
    }
}
