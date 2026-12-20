use super::websocket::WebsocketSend;
use super::*;
use crate::urp::stream_decode::UpstreamEventStream;

/// Upstream transport of one try.
#[derive(Clone, Copy)]
pub(super) enum Transport {
    Http(HttpTransport),
    /// WS2c: a Responses `prefer_ws` try collected from the upstream
    /// WebSocket pool. A cold pool or a failed handshake sends the untouched
    /// body over the carried HTTP transport instead.
    CollectedWebsocket(HttpTransport),
}

/// HTTP transport of one try.
#[derive(Clone, Copy)]
pub(super) enum HttpTransport {
    /// The upstream streams and the reply is collected into one response.
    CollectedStream,
    /// RCD-D16 multipart OpenAI image edit with a JSON reply.
    MultipartEdit,
    /// JSON request with a JSON reply.
    Json,
}

/// The HTTP transport and upstream path of a transformed, encoded request.
pub(super) fn upstream_route(
    req: &urp::UrpRequest,
    provider_type: ProviderType,
) -> (HttpTransport, String) {
    let openai_image_edit = provider_type == ProviderType::OpenaiImage
        && urp::encode::openai_image::has_user_image_input(req);
    let path = if openai_image_edit {
        "/v1/images/edits".to_string()
    } else {
        upstream_path_for_request(
            provider_type,
            &req.model,
            req.stream.unwrap_or(false),
            req.context.gemini_v1,
        )
    };
    let transport = if req.stream == Some(true)
        && supports_nonstream_upstream_stream_collection(provider_type)
    {
        HttpTransport::CollectedStream
    } else if openai_image_edit && !urp::encode::openai_image::edit_requires_json(req) {
        HttpTransport::MultipartEdit
    } else {
        HttpTransport::Json
    };
    (transport, path)
}

fn supports_nonstream_upstream_stream_collection(provider_type: ProviderType) -> bool {
    matches!(
        provider_type,
        ProviderType::Responses | ProviderType::OpenaiImage | ProviderType::OpenrouterImage
    )
}

/// What the upstream exchange of one try produced, when it did not end the
/// request.
// Built once per try and moved straight to its handler; boxing the collected
// response would only add an allocation.
#[allow(clippy::large_enum_variant)]
pub(super) enum Exchange {
    Reply(Reply),
    /// Transport or HTTP failure; the capture dump records it.
    CallFailed(UpstreamCallError),
    /// Channel setup or collection failed without a completed reply.
    AttemptFailed(AppError),
}

/// A successful upstream reply.
#[allow(clippy::large_enum_variant)]
pub(super) enum Reply {
    /// A provider JSON body to decode.
    Body(Value, upstream::FailureResponse),
    /// A stream-collected terminal response and observed upstream metadata.
    Collected {
        response: urp::UrpResponse,
        observed_model: Option<String>,
        billing_fields: ResponseBillingFields,
    },
}

/// A stream-collected terminal response, the observed upstream model, and
/// the billing fields of the stream.
pub(super) type CollectedReply = (urp::UrpResponse, Option<String>, ResponseBillingFields);

impl Reply {
    pub(super) fn collected((response, observed_model, billing_fields): CollectedReply) -> Self {
        Self::Collected {
            response,
            observed_model,
            billing_fields,
        }
    }
}

impl NonstreamRun<'_> {
    /// Sends the encoded body over the try's transport. Each transport
    /// consumes `upstream_body` before awaiting upstream, keeping it only for
    /// a capture session (FP6j-2). `Err` ends the request.
    pub(super) async fn send_upstream(
        &mut self,
        attempt: &mut MonoizeAttempt,
        call: &mut AttemptCall,
        upstream_body: Value,
    ) -> AppResult<Exchange> {
        let (transport, upstream_body) = match call.transport {
            Transport::Http(transport) => (transport, upstream_body),
            Transport::CollectedWebsocket(fallback) => {
                match Box::pin(self.send_websocket(attempt, call, upstream_body)).await? {
                    WebsocketSend::Done(exchange) => return Ok(*exchange),
                    WebsocketSend::Fallback(body) => (fallback, body),
                }
            }
        };
        call.continuation.stored = self.ws_identity.stored_turn(
            self.inputs.auth,
            attempt,
            &upstream_body,
            call.cached_ws_prefix.as_ref(),
        );
        let http = match client_http_for_attempt(self.inputs.state, attempt) {
            Ok(http) => http,
            Err(err) => {
                call.capture_upstream_request = self
                    .inputs
                    .capture
                    .session
                    .is_some()
                    .then_some(upstream_body);
                return Ok(Exchange::AttemptFailed(err));
            }
        };
        match transport {
            HttpTransport::CollectedStream => {
                Box::pin(self.send_collected_stream(&http, attempt, call, upstream_body)).await
            }
            HttpTransport::MultipartEdit => {
                Box::pin(self.send_multipart_edit(&http, attempt, call, upstream_body)).await
            }
            HttpTransport::Json => {
                Box::pin(self.send_json(&http, attempt, call, upstream_body)).await
            }
        }
    }

    async fn send_collected_stream(
        &mut self,
        http: &reqwest::Client,
        attempt: &mut MonoizeAttempt,
        call: &mut AttemptCall,
        upstream_body: Value,
    ) -> AppResult<Exchange> {
        let stream_idle_timeout_ms = attempt.runtime().stream_idle_timeout_ms.max(1);
        let decode_request = build_stream_decode_request(&call.req);
        let pending_request_envelope_extra = find_pending_request_envelope_extra(&call.req.input);
        let mut extra_headers = attempt_extra_headers(attempt, &upstream_body);
        strip_client_wire_accept(attempt, &mut extra_headers);
        attempt.session_affinity_value = resolve_session_affinity_value(attempt, &upstream_body);
        if call.slot.attempt_number == 1 {
            metrics::histogram!("monoize_post_receive_prep_seconds")
                .record(self.started_at.elapsed().as_secs_f64());
        }
        let image_route = openai_image_stream_route(attempt, &call.req);
        let responses = attempt.provider_type == ProviderType::Responses;
        // Streaming edits use the same JSON or multipart transport as
        // non-streaming edits.
        let mut sends = StoredSends::new(responses, call.continuation.stored.take(), upstream_body);
        let stream_call = loop {
            let sent =
                call_streaming_image_capable_upstream_with_route(ImageCapableStreamRequest {
                    http,
                    attempt,
                    req_attempt: &call.req,
                    image_route,
                    upstream_body: sends.body(),
                    timeout_ms: attempt.request_timeout_ms.saturating_mul(10).max(600_000),
                    extra_headers: &extra_headers,
                    capture_active: self.inputs.capture.session.is_some(),
                })
                .await;
            let rejected = sent
                .as_ref()
                .is_ok_and(|call| call.result.as_ref().is_err_and(rejects_stored_parent));
            if !sends.resend(rejected) {
                break sent;
            }
        };
        call.continuation = sends.finish();
        let stream_call = match stream_call {
            Ok(stream_call) => stream_call,
            Err(err) if err.target_capability => return Err(err),
            Err(err) => return Err(self.fail_request(attempt, err).await),
        };
        call.path = stream_call.path;
        call.capture_upstream_request = stream_call.capture_upstream_request;
        let upstream_resp = match stream_call.result {
            Ok(upstream_resp) => upstream_resp,
            Err(err) => return Ok(Exchange::CallFailed(err)),
        };
        call.forwarded_headers = upstream::forwarded_response_headers(upstream_resp.headers());
        release_encoded_input(&mut call.req, &self.inputs.capture);
        let collected = collect_streamed_upstream_response(
            decode_request,
            pending_request_envelope_extra,
            attempt,
            upstream_resp,
            self.started_at,
            &self.logical_model,
            stream_idle_timeout_ms,
        )
        .await;
        match collected {
            Ok(collected) => Ok(Exchange::Reply(Reply::collected(collected))),
            Err(CollectedUpstreamError::Internal(err)) => {
                self.capture_failure(attempt, call, &err).await;
                Err(self.fail_request(attempt, err).await)
            }
            Err(CollectedUpstreamError::Upstream(mut err)) => {
                // Headers of the error frame describe the failure more
                // precisely than the `200` response headers.
                for (name, value) in std::mem::take(&mut call.forwarded_headers) {
                    if !err
                        .forwarded_headers
                        .iter()
                        .any(|(present, _)| *present == name)
                    {
                        err.forwarded_headers.push((name, value));
                    }
                }
                Ok(Exchange::AttemptFailed(err))
            }
        }
    }

    async fn send_multipart_edit(
        &mut self,
        http: &reqwest::Client,
        attempt: &mut MonoizeAttempt,
        call: &mut AttemptCall,
        upstream_body: Value,
    ) -> AppResult<Exchange> {
        let capture_active = self.inputs.capture.session.is_some();
        let form = urp::encode::openai_image::multipart_fields(&call.req, &call.req.model)
            .and_then(|fields| {
                // RCD-D6a: capture the multipart body from the same field
                // list the sent form is built from.
                if capture_active {
                    call.capture_upstream_request = Some(
                        crate::request_capture::multipart_capture_object_from_upstream_fields(
                            &fields,
                        ),
                    );
                }
                urp::encode::openai_image::form_from_fields(fields).map_err(Into::into)
            });
        let form = match form {
            Ok(form) => form,
            Err(error) => {
                let err = upstream_encode_error("invalid_request", error);
                return Err(if err.target_capability {
                    err
                } else {
                    self.fail_request(attempt, err).await
                });
            }
        };
        release_encoded_input(&mut call.req, &self.inputs.capture);
        let extra_headers = attempt_extra_headers(attempt, &upstream_body);
        attempt.session_affinity_value = resolve_session_affinity_value(attempt, &upstream_body);
        drop(upstream_body);
        let provider = build_channel_provider_config(attempt);
        if call.slot.attempt_number == 1 {
            metrics::histogram!("monoize_post_receive_prep_seconds")
                .record(self.started_at.elapsed().as_secs_f64());
        }
        let result = upstream::call_upstream_multipart_json_with_timeout_and_headers(
            http,
            &provider,
            &attempt.api_key,
            &call.path,
            form,
            attempt.request_timeout_ms,
            &extra_headers,
        )
        .await;
        Ok(match result {
            Ok((value, headers, failure_response)) => {
                call.forwarded_headers = headers;
                Exchange::Reply(Reply::Body(value, failure_response))
            }
            Err(err) => Exchange::CallFailed(err),
        })
    }

    async fn send_json(
        &self,
        http: &reqwest::Client,
        attempt: &mut MonoizeAttempt,
        call: &mut AttemptCall,
        upstream_body: Value,
    ) -> AppResult<Exchange> {
        release_encoded_input(&mut call.req, &self.inputs.capture);
        if self.inputs.capture.session.is_none() {
            if attempt.provider_type == ProviderType::ChatCompletion {
                call.req.extra_body.retain(|key, _| key == "audio");
            } else {
                call.req.extra_body.clear();
            }
        }
        let extra_headers = attempt_extra_headers(attempt, &upstream_body);
        attempt.session_affinity_value = resolve_session_affinity_value(attempt, &upstream_body);
        let capture_active = self.inputs.capture.session.is_some();
        let provider = build_channel_provider_config(attempt);
        if call.slot.attempt_number == 1 {
            metrics::histogram!("monoize_post_receive_prep_seconds")
                .record(self.started_at.elapsed().as_secs_f64());
        }
        let responses = attempt.provider_type == ProviderType::Responses;
        let mut sends = StoredSends::new(responses, call.continuation.stored.take(), upstream_body);
        let result = loop {
            let upstream_body = sends.body();
            let body = if capture_active {
                let body = upstream::JsonBody::new(&upstream_body);
                call.capture_upstream_request = Some(upstream_body);
                body
            } else {
                upstream::JsonBody::from_value(upstream_body)
            };
            let sent = upstream::call_upstream_json_with_response_headers(
                http,
                &provider,
                &attempt.api_key,
                &call.path,
                body,
                attempt.request_timeout_ms,
                &extra_headers,
            )
            .await;
            if !sends.resend(sent.as_ref().is_err_and(rejects_stored_parent)) {
                break sent;
            }
        };
        call.continuation = sends.finish();
        Ok(match result {
            Ok((value, headers, failure_response)) => {
                call.forwarded_headers = headers;
                Exchange::Reply(Reply::Body(value, failure_response))
            }
            Err(err) => Exchange::CallFailed(err),
        })
    }
}

pub(super) enum CollectedUpstreamError {
    Internal(AppError),
    Upstream(AppError),
}

async fn collect_streamed_upstream_response(
    decode_request: crate::urp::stream_decode::StreamDecodeRequest,
    pending_request_envelope_extra: Option<HashMap<String, Value>>,
    attempt: &MonoizeAttempt,
    upstream_resp: reqwest::Response,
    started_at: std::time::Instant,
    logical_model: &str,
    stream_idle_timeout_ms: u64,
) -> Result<CollectedReply, CollectedUpstreamError> {
    let upstream_response = upstream::FailureResponse::from_http(&upstream_resp);
    let runtime_metrics = Arc::new(Mutex::new(StreamRuntimeMetrics {
        terminal: StreamTerminalDiagnostics {
            upstream_response,
            ..Default::default()
        },
        ..Default::default()
    }));
    let stream = UpstreamEventStream::from_http(
        decode_request,
        pending_request_envelope_extra,
        attempt.provider_type,
        upstream_resp,
        crate::urp::stream_decode::StreamDecodeContext {
            started_at: Some(started_at),
            runtime_metrics: Some(runtime_metrics.clone()),
            idle_timeout_ms: stream_idle_timeout_ms,
            chat_wire_paths: attempt.chat_wire_paths(),
        },
    );
    collect_event_stream(stream, &runtime_metrics, upstream_response, logical_model).await
}

/// A native stream `Error` event, held until the terminal diagnostics of the
/// stream are final.
struct StreamErrorEvent {
    code: Option<String>,
    message: String,
    detail: Box<urp::StreamErrorDetail>,
    extra_body: HashMap<String, Value>,
}

impl StreamErrorEvent {
    /// The attempt failure of the event, with its status chosen as for a
    /// stream that fails before output. `upstream_status` stays unset: the
    /// decoder, not an HTTP response, reported the status (RTA-6c).
    fn into_error(self, terminal_status: Option<u16>) -> AppError {
        let details = crate::error::StreamErrorDetails::from_event(
            self.code.as_deref(),
            &self.detail,
            &self.extra_body,
        );
        let explicit_status = details.explicit_status;
        let error_type = details.error_type.map(str::to_owned);
        let code = self
            .code
            .unwrap_or_else(|| "upstream_stream_error".to_string());
        let status = pre_output_error_status(
            explicit_status,
            terminal_status.unwrap_or(StatusCode::BAD_GATEWAY.as_u16()),
            &code,
            error_type.as_deref(),
        );
        let mut error = AppError::new(status, code, self.message);
        if let Some(error_type) = error_type {
            error.error_type = error_type;
        }
        error.forwarded_headers = crate::error::stream_error_forwarded_headers(&self.detail);
        match self.detail.param {
            Some(Some(param)) => error.param = Some(param),
            Some(None) => error.param_is_null = true,
            None => {}
        }
        error
    }
}

/// Drains a decoded upstream stream into its terminal response. A native
/// `Error` event, a decode failure, or a stream without a terminal response
/// is an upstream failure of the attempt.
pub(super) async fn collect_event_stream(
    mut stream: UpstreamEventStream,
    runtime_metrics: &Mutex<StreamRuntimeMetrics>,
    upstream_response: upstream::FailureResponse,
    logical_model: &str,
) -> Result<CollectedReply, CollectedUpstreamError> {
    let mut meta = CollectedStreamMeta::default();
    let mut final_response: Option<urp::UrpResponse> = None;
    let mut stream_error: Option<StreamErrorEvent> = None;
    let mut decoded: AppResult<()> = Ok(());
    loop {
        match stream.next().await {
            Ok(Some(event)) => match event {
                crate::urp::UrpStreamEvent::ResponseStart {
                    id,
                    model,
                    created_at,
                    ..
                } => meta.observe_start(id, model, created_at),
                crate::urp::UrpStreamEvent::ResponseDone {
                    outcome,
                    finish_reason,
                    usage,
                    output,
                    extra_body,
                } => {
                    final_response = Some(meta.build_response(
                        logical_model,
                        outcome,
                        finish_reason,
                        usage,
                        output,
                        extra_body,
                    ));
                }
                crate::urp::UrpStreamEvent::Error {
                    code,
                    message,
                    detail,
                    extra_body,
                } => {
                    stream_error = Some(StreamErrorEvent {
                        code,
                        message,
                        detail,
                        extra_body,
                    });
                }
                _ => {}
            },
            Ok(None) => break,
            Err(err) => {
                decoded = Err(err);
                break;
            }
        }
    }
    let shutdown = stream.shutdown().await;
    if decoded.is_ok() {
        decoded = shutdown;
    }
    let mut metrics = runtime_metrics.lock().await;
    let terminal_status = metrics
        .terminal
        .terminal_error
        .as_ref()
        .map(|terminal| terminal.http_status);
    let stream_error = stream_error.map(|event| event.into_error(terminal_status));
    if let Some(terminal) = metrics.terminal.terminal_error.as_ref() {
        let (code, error_type) = metrics.terminal.upstream_error_fields();
        let error = stream_error.or_else(|| decoded.err()).unwrap_or_else(|| {
            AppError::new(StatusCode::BAD_GATEWAY, &terminal.code, &terminal.message)
        });
        let mut error = error.with_upstream_error(
            None,
            code.map(str::to_owned),
            error_type.map(str::to_owned),
            terminal.param.clone(),
        );
        metrics.terminal.apply_failure_evidence(&mut error);
        return Err(CollectedUpstreamError::Upstream(error));
    }
    if let Some(mut err) = stream_error {
        attach_collected_stream_failure_evidence(&mut err, upstream_response);
        return Err(CollectedUpstreamError::Upstream(err));
    }
    decoded.map_err(|mut error| {
        if error.code == "task_panic" {
            return CollectedUpstreamError::Internal(error);
        }
        error.retry_after_seconds = upstream_response.retry_after_seconds();
        attach_collected_stream_failure_evidence(&mut error, upstream_response);
        CollectedUpstreamError::Upstream(error)
    })?;
    final_response
        .map(|response| {
            (
                response,
                metrics.response_model.take(),
                std::mem::take(&mut metrics.response_billing_fields),
            )
        })
        .ok_or_else(|| {
            let mut error = AppError::new(
                StatusCode::BAD_GATEWAY,
                "upstream_stream_error",
                "stream completed without terminal response",
            );
            error.retry_after_seconds = upstream_response.retry_after_seconds();
            attach_collected_stream_failure_evidence(&mut error, upstream_response);
            CollectedUpstreamError::Upstream(error)
        })
}
