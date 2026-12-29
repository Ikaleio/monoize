//! Shared attempt loop for the non-streaming JSON endpoints of embeddings and decisions.

use super::*;
use crate::capture::{self, AttemptInfo, CaptureDownstreamProtocol, Reason, Recorder};
use crate::payload::JsonKind;
use crate::urp::Protocol;
use crate::urp::Usage;
use futures_util::{StreamExt, TryStreamExt, stream};
use std::borrow::Cow;

/// Calls of one attempt that run at once.
const PARALLEL_CALLS: usize = 4;

/// What one attempt sends.
pub(super) struct UpstreamCall {
    pub(super) path: Cow<'static, str>,
    /// Several when the upstream takes less at once than the client sent.
    pub(super) bodies: Vec<Value>,
    pub(super) answer: JsonKind,
}

pub(super) trait JsonForwardEndpoint {
    /// Whether the client reads what this upstream answers, also its headers.
    fn same_family(&self, provider: ProviderType) -> bool;

    /// The protocol that reads an upstream error for a client of any family. `None` when only a
    /// client of the same family can read it.
    fn error_protocol(&self, _provider: ProviderType) -> Option<Protocol> {
        None
    }

    fn upstream_call(&self, attempt: &MonoizeAttempt) -> AppResult<UpstreamCall>;

    /// Puts the answers to all bodies of a call together.
    fn join(&self, mut answers: Vec<Value>) -> Value {
        answers.pop().unwrap_or_default()
    }

    /// Converts a successful upstream body into the downstream body. An error
    /// counts as a failure of this attempt, and the loop moves to the next one.
    fn downstream_body(&self, attempt: &MonoizeAttempt, upstream: Value) -> AppResult<Value>;
}

pub(super) struct JsonForward<'a> {
    pub state: &'a Gateway,
    pub auth: &'a crate::auth::AuthResult,
    pub headers: &'a HeaderMap,
    pub logical_model: &'a str,
    pub started_at: Instant,
    pub protocol: CaptureDownstreamProtocol,
    pub body: &'a Value,
}

struct JsonForwardExecution<'a> {
    context: JsonForward<'a>,
    request_id: Option<String>,
    request_ip: Option<String>,
    capture: Option<Recorder>,
}

enum JsonAttemptResponse {
    Delivered(Value, Option<String>),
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
    mut attempts: Vec<MonoizeAttempt>,
    endpoint: &impl JsonForwardEndpoint,
) -> AppResult<Response> {
    let request_id = extract_request_id(ctx.headers);
    let capture = ctx
        .state
        .start_wire_capture(ctx.auth, request_id.as_deref(), ctx.protocol, false)
        .await;
    if let Some(capture) = &capture {
        capture.client_request(ctx.headers, ctx.body.clone());
    }
    let execution = JsonForwardExecution {
        request_id,
        request_ip: extract_client_ip(ctx.headers),
        capture,
        context: ctx,
    };
    let ctx = &execution.context;
    let record = ctx
        .state
        .request_config()
        .session
        .clone()
        .open(
            ctx.auth,
            execution.log_context(),
            &mut attempts,
            None,
            false,
        )
        .await?;
    let result = execution.run(attempts, endpoint, record).await;
    if let Some(capture) = &execution.capture {
        match &result {
            Ok((_, usage)) => capture.note_usage(usage.as_ref()),
            Err(_) => capture.note(Reason::Error),
        }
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
    pub(super) async fn classify(self, state: &Gateway, protocol: Protocol) -> JsonAttemptFailure {
        match self {
            Self::Local(error) => JsonAttemptFailure { error, class: None },
            Self::Upstream(error) => {
                let class = classify_retryable_failure(&error);
                let mask = state.monoize_runtime.read().await.mask_sensitive_info;
                JsonAttemptFailure {
                    error: upstream_error_to_app(error, Some(protocol), mask),
                    class,
                }
            }
        }
    }
}

/// Keep the native tree only for another dispatch. Otherwise the upload owns
/// it, including any request-scoped spool references.
pub(super) async fn call_json_attempt(
    state: &Gateway,
    attempt: &mut MonoizeAttempt,
    path: &str,
    body: &mut Value,
    retain_body: bool,
    answer: JsonKind,
) -> Result<upstream::JsonResponse, JsonCallError> {
    let provider = build_channel_provider_config(attempt);
    let http = client_http_for_attempt(state, attempt)?;
    let extra_headers = attempt_extra_headers(attempt, body);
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
        encoded.expecting(answer),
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
    /// A failure of one body fails the whole call.
    async fn send(
        &self,
        attempt: &mut MonoizeAttempt,
        call: &mut UpstreamCall,
        endpoint: &impl JsonForwardEndpoint,
    ) -> Result<(Value, crate::error::ForwardedHeaders), JsonCallError> {
        let state = self.context.state;
        // Every attempt gets bodies of its own.
        let retain = false;
        let (path, kind) = (call.path.as_ref(), call.answer);
        if let [body] = call.bodies.as_mut_slice() {
            let (answer, headers, _) =
                call_json_attempt(state, attempt, path, body, retain, kind).await?;
            return Ok((answer, headers));
        }
        let mut calls = Vec::with_capacity(call.bodies.len());
        for body in &mut call.bodies {
            let mut attempt = attempt.clone();
            calls.push(async move {
                call_json_attempt(state, &mut attempt, path, body, retain, kind).await
            });
        }
        let answers: Vec<_> = stream::iter(calls)
            .buffered(PARALLEL_CALLS)
            .try_collect()
            .await?;
        let mut headers = Vec::new();
        let answers = answers.into_iter().map(|(answer, latest, _)| {
            headers = latest;
            answer
        });
        let answer = endpoint.join(answers.collect());
        Ok((answer, headers))
    }

    async fn run(
        &self,
        attempts: Vec<MonoizeAttempt>,
        endpoint: &impl JsonForwardEndpoint,
        mut record: Box<dyn RequestRecord>,
    ) -> AppResult<(Response, Option<Usage>)> {
        let ctx = &self.context;
        let mut driver = AttemptDriver::new(attempts);
        while let Some(mut slot) = driver.next(ctx.state).await {
            let mut call = endpoint.upstream_call(&slot.attempt)?;
            let tap = self.capture.as_ref().map(|capture| {
                capture.clone().attempt(AttemptInfo {
                    number: 0,
                    provider_id: slot.attempt.provider_id.clone(),
                    channel_id: slot.attempt.channel_id.clone(),
                    provider_type: slot.attempt.provider_type,
                    upstream_model: slot.attempt.upstream_model.clone(),
                    transforms: json!([]),
                })
            });
            let sent = self.send(&mut slot.attempt, &mut call, endpoint);
            let result = capture::during(tap.clone(), sent).await;
            let mut usage = None;
            let mut forwarded_headers = Vec::new();
            let outcome = match result {
                Ok((value, headers)) => {
                    if endpoint.same_family(slot.attempt.provider_type) {
                        forwarded_headers = headers;
                    }
                    usage = read_usage(&value);
                    self.accept(
                        &slot.attempt,
                        value,
                        usage.as_ref(),
                        endpoint,
                        record.as_ref(),
                    )
                    .await
                }
                Err(error) => {
                    // The codec of Chat hands on any body as it came.
                    let protocol = endpoint
                        .error_protocol(slot.attempt.provider_type)
                        .unwrap_or(Protocol::ChatCompletion);
                    let failure = error.classify(ctx.state, protocol).await;
                    Ok(JsonAttemptResponse::Failed(failure))
                }
            };
            let (body, upstream_response_model) = match outcome {
                Ok(JsonAttemptResponse::Delivered(body, model)) => (body, model),
                Err(mut error) => {
                    record.finish(
                        ctx.auth,
                        self.log_context(),
                        Outcome::Error(Some(&slot.attempt), &error, driver.tried_providers),
                    );
                    error.forwarded_headers = forwarded_headers;
                    if let Some(tap) = tap {
                        tap.end(Some(exchange::capture::describe(&error)));
                    }
                    return Err(error);
                }
                Ok(JsonAttemptResponse::Invalid(mut error)) => {
                    error.forwarded_headers = forwarded_headers;
                    if let Some(tap) = tap {
                        tap.end(Some(exchange::capture::describe(&error)));
                    }
                    driver
                        .record_terminal_failure(ctx.state, &slot, &error, None)
                        .await;
                    continue;
                }
                Ok(JsonAttemptResponse::Failed(failure)) => {
                    if let Some(tap) = tap {
                        tap.end(Some(exchange::capture::describe(&failure.error)));
                    }
                    driver
                        .fail(ctx.state, slot, &failure.error, failure.class)
                        .await;
                    continue;
                }
            };
            record
                .settle(ctx.auth, &slot.attempt, Answer::Json(usage.as_ref()))
                .await;
            let success = RequestLogSuccess {
                usage: usage.as_ref(),
                ttfb_ms: None,
                ttft_ms: None,
                meter: None,
                tried_providers: driver.tried_providers,
                client_gone: false,
                upstream_response_model,
                upstream_dispatch: None,
            };
            record.finish(
                ctx.auth,
                self.log_context(),
                Outcome::Success(&slot.attempt, success),
            );
            let mut response = crate::payload::json_response(body);
            crate::error::append_forwarded_headers(&mut response, forwarded_headers);
            if let Some(tap) = tap {
                tap.end(None);
            }
            return Ok((response, usage));
        }
        self.exhausted(driver, endpoint, record)
    }

    fn exhausted(
        &self,
        driver: AttemptDriver,
        endpoint: &impl JsonForwardEndpoint,
        record: Box<dyn RequestRecord>,
    ) -> AppResult<(Response, Option<Usage>)> {
        let ctx = &self.context;
        let same = |provider| endpoint.same_family(provider);
        let mut error = driver.exhausted_error_for(ctx.logical_model, same);
        let last = driver.last_failed_attempt.as_ref();
        if last.is_some_and(|attempt| {
            let provider = attempt.provider_type;
            !same(provider) && endpoint.error_protocol(provider).is_none()
        }) {
            error.reported = None;
        }
        record.finish(
            ctx.auth,
            self.log_context(),
            Outcome::Error(last, &error, driver.tried_providers),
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
        usage: Option<&Usage>,
        endpoint: &impl JsonForwardEndpoint,
        record: &dyn RequestRecord,
    ) -> AppResult<JsonAttemptResponse> {
        let ctx = &self.context;
        record.channel(ctx.auth, self.log_context(), attempt, usage);
        record.check_usage(attempt, usage)?;
        let upstream_response_model = mismatched_upstream_response_model(
            &attempt.upstream_model,
            value.get("model").and_then(Value::as_str).unwrap_or(""),
        );
        let body = match endpoint.downstream_body(attempt, value) {
            Ok(body) => body,
            Err(error) => return Ok(JsonAttemptResponse::Invalid(error)),
        };
        mark_channel_success(ctx.state, attempt).await;
        Ok(JsonAttemptResponse::Delivered(
            body,
            upstream_response_model,
        ))
    }
}
