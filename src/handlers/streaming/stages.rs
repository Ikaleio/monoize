use super::*;

/// The decoder task inputs of one live slot.
pub(super) struct StreamDecoder {
    pub(super) decode_request: urp::stream_decode::StreamDecodeRequest,
    pub(super) pending_request_envelope_extra: Option<HashMap<String, Value>>,
    pub(super) provider_type: ProviderType,
    pub(super) started_at: std::time::Instant,
    pub(super) runtime_metrics: Arc<Mutex<StreamRuntimeMetrics>>,
    pub(super) idle_timeout_ms: u64,
    pub(super) chat_wire_paths: Option<urp::capabilities::ChatWirePaths>,
}

impl StreamDecoder {
    pub(super) fn open(self, source: StreamUpstreamSource) -> UpstreamEventStream {
        let Self {
            decode_request,
            pending_request_envelope_extra,
            provider_type,
            started_at,
            runtime_metrics,
            idle_timeout_ms,
            chat_wire_paths,
        } = self;
        match source {
            StreamUpstreamSource::Http(upstream_resp) => UpstreamEventStream::from_http(
                decode_request,
                pending_request_envelope_extra,
                provider_type,
                *upstream_resp,
                crate::urp::stream_decode::StreamDecodeContext {
                    started_at: Some(started_at),
                    runtime_metrics: Some(runtime_metrics),
                    idle_timeout_ms,
                    chat_wire_paths,
                },
            ),
            StreamUpstreamSource::ResponsesWebSocket { source, turn } => {
                let (frame_tx, frame_rx) = mpsc::channel(8);
                crate::upstream_websocket::spawn_turn_feeder(
                    *source,
                    *turn,
                    frame_tx,
                    idle_timeout_ms,
                    started_at,
                    runtime_metrics.clone(),
                );
                UpstreamEventStream::from_responses_ws_frames(
                    &decode_request,
                    pending_request_envelope_extra,
                    frame_rx,
                    Some(started_at),
                    Some(runtime_metrics),
                    idle_timeout_ms,
                )
            }
            StreamUpstreamSource::LocalFrames(local_frames) => {
                UpstreamEventStream::from_responses_local_frames(
                    &decode_request,
                    pending_request_envelope_extra,
                    local_frames,
                    Some(started_at),
                    Some(runtime_metrics),
                    idle_timeout_ms,
                )
            }
        }
    }
}

/// STRM-2a: an upstream stream that produced its first output event. The
/// buffered `ResponseStart` and `ProviderControl` events precede that event in
/// decoder order.
pub(super) struct CommittedUpstreamStream {
    pub(super) buffered: Vec<crate::urp::UrpStreamEvent>,
    pub(super) stream: UpstreamEventStream,
}

/// STRM-2b: an upstream stream that failed before its first output event.
pub(super) struct PreOutputStreamFailure {
    pub(super) error: AppError,
    pub(super) failure_class: Option<RetryableFailureClass>,
}

/// STRM-2a: upper bound on events held before the first output event.
const PRE_OUTPUT_BUFFER_MAX_EVENTS: usize = 256;

/// `ResponseStart` and provider-control events precede the first output. A Chat
/// `delta` control event does not: it carries delta members without a typed
/// node, which are output of the model.
fn precedes_output(event: &urp::UrpStreamEvent) -> bool {
    match event {
        urp::UrpStreamEvent::ResponseStart { .. } => true,
        urp::UrpStreamEvent::ProviderControl {
            protocol,
            event_name,
            ..
        } => protocol != "chat_completion" || event_name != "delta",
        _ => false,
    }
}

fn classify_pre_output_failure(
    mut error: AppError,
    retry_after_seconds: Option<u16>,
) -> PreOutputStreamFailure {
    let failure_class = classify_channel_health_failure(
        error.upstream_status,
        error.upstream_code.as_deref(),
        error.upstream_type.as_deref(),
    )
    .or_else(|| is_upstream_adapter_failure(&error).then_some(RetryableFailureClass::Transient));
    if failure_class.is_some() {
        error.retry_after_seconds = retry_after_seconds;
    }
    PreOutputStreamFailure {
        error,
        failure_class,
    }
}

async fn pre_output_error_event_failure(
    code: Option<String>,
    message: String,
    detail: &urp::StreamErrorDetail,
    explicit_status: Option<StatusCode>,
    runtime_metrics: &Arc<Mutex<StreamRuntimeMetrics>>,
) -> PreOutputStreamFailure {
    let mut guard = runtime_metrics.lock().await;
    let terminal = guard.terminal.terminal_error.as_ref();
    let http_status = terminal
        .map(|terminal| terminal.http_status)
        .unwrap_or(StatusCode::BAD_GATEWAY.as_u16());
    let (reported_code, error_type) = guard.terminal.upstream_error_fields();
    let reported_code = reported_code.or(code.as_deref());
    let failure_class = classify_channel_health_failure(
        Some(explicit_status.map_or(http_status, |status| status.as_u16())),
        reported_code,
        error_type,
    );
    let error_type = error_type.map(str::to_owned);
    let reported_code = reported_code.map(str::to_owned);
    let param = terminal.and_then(|terminal| terminal.param.clone());
    let code = code.unwrap_or_else(|| "upstream_stream_error".to_string());
    // `upstream_status` stays unset: the status is synthesized by the
    // decoder and must not trigger an RTA-6c shared-origin blast.
    let status =
        pre_output_error_status(explicit_status, http_status, &code, error_type.as_deref());
    let mut error = AppError::new(status, code, message).with_upstream_error(
        None,
        reported_code,
        error_type,
        param,
    );
    guard.terminal.apply_failure_evidence(&mut error);
    // SE1d: a WebSocket error frame carries its HTTP metadata in `headers`.
    error.forwarded_headers = crate::error::stream_error_forwarded_headers(detail);
    error.param_is_null |= matches!(detail.param, Some(None));
    if error.reported_error.is_reported() {
        error
            .reported_error
            .attach_failure_response(guard.terminal.upstream_response);
    }
    PreOutputStreamFailure {
        error,
        failure_class,
    }
}

/// Waits for the decoder's first output event. A terminal error or stream end
/// inside the window ends the attempt so the router can fall back (STRM-2b).
/// Provider-control events that precede the output never close the window and
/// never count as the first WebSocket frame for FP4h, so an upstream rejection
/// after them keeps its native status.
pub(super) async fn probe_stream_first_output(
    mut stream: UpstreamEventStream,
    runtime_metrics: &Arc<Mutex<StreamRuntimeMetrics>>,
    commit: &StreamCommit,
    retry_after_seconds: Option<u16>,
) -> Result<CommittedUpstreamStream, PreOutputStreamFailure> {
    let mut buffered = Vec::new();
    loop {
        match stream.next().await {
            Ok(Some(event))
                if buffered.len() >= PRE_OUTPUT_BUFFER_MAX_EVENTS && precedes_output(&event) =>
            {
                stream.abort();
                return Err(PreOutputStreamFailure {
                    error: AppError::new(
                        StatusCode::BAD_GATEWAY,
                        "upstream_control_overflow",
                        "upstream sent too many control events before its first output",
                    )
                    .with_type("server_error"),
                    failure_class: Some(RetryableFailureClass::Transient),
                });
            }
            Ok(Some(event)) if precedes_output(&event) => {
                if matches!(&event, urp::UrpStreamEvent::ResponseStart { .. }) {
                    commit.accept(Vec::new());
                }
                buffered.push(event);
            }
            Ok(Some(crate::urp::UrpStreamEvent::Error {
                code,
                message,
                detail,
                extra_body,
            })) => {
                let _ = stream.shutdown().await;
                let explicit_status = crate::error::StreamErrorDetails::from_event(
                    code.as_deref(),
                    &detail,
                    &extra_body,
                )
                .explicit_status;
                return Err(pre_output_error_event_failure(
                    code,
                    message,
                    &detail,
                    explicit_status,
                    runtime_metrics,
                )
                .await);
            }
            Ok(Some(event)) => {
                commit.accept(Vec::new());
                buffered.push(event);
                return Ok(CommittedUpstreamStream { buffered, stream });
            }
            Ok(None) => {
                let error = AppError::new(
                    StatusCode::BAD_GATEWAY,
                    "upstream_stream_error",
                    "upstream stream ended before its first output event",
                );
                return Err(classify_pre_output_failure(error, retry_after_seconds));
            }
            Err(error) => {
                return Err(classify_pre_output_failure(error, retry_after_seconds));
            }
        }
    }
}

pub(super) fn estimated_tokens_from_utf8_bytes(bytes: u64) -> u64 {
    bytes.div_ceil(4)
}

pub(super) fn decoded_visible_output_bytes(output: &[urp::Node]) -> u64 {
    output.iter().fold(0u64, |total, node| {
        let bytes = match node {
            urp::Node::Text { content, .. } | urp::Node::Refusal { content, .. } => {
                content.len() as u64
            }
            _ => 0,
        };
        total.saturating_add(bytes)
    })
}

pub(super) fn reconstructed_from_response_done(event: &urp::UrpStreamEvent) -> Option<Value> {
    let urp::UrpStreamEvent::ResponseDone {
        outcome,
        finish_reason,
        usage,
        output,
        extra_body,
    } = event
    else {
        return None;
    };
    let mut object = serde_json::Map::new();
    if let Some(outcome) = outcome {
        object.insert("outcome".into(), json!(outcome));
    }
    if let Some(finish_reason) = finish_reason {
        object.insert("finish_reason".to_string(), json!(finish_reason));
    }
    if let Some(usage) = usage {
        object.insert("usage".to_string(), json!(usage));
    }
    // RCD-D10a: `output` is `Node[]`; the stream-only `node_index` stays out of dumps.
    let nodes: Vec<&urp::Node> = output.iter().map(|entry| &entry.node).collect();
    object.insert("output".to_string(), json!(nodes));
    for (key, value) in extra_body {
        object.insert(key.clone(), value.clone());
    }
    Some(Value::Object(object))
}

/// RCD-D10a (`request-capture-dumps.spec.md`): between response transforms
/// and downstream encoding, retain the terminal `response_done` event as the
/// URP non-stream reconstruction `{finish_reason?, usage?, output, ...extra}`.
/// This stage is only inserted when a capture session is active. The Image
/// API stream-collected path (RCD-D10c) reuses it between decode and response
/// transforms instead.
pub(in crate::handlers) async fn retain_reconstructed_urp_response(
    mut rx: mpsc::Receiver<urp::UrpStreamEvent>,
    tx: mpsc::Sender<urp::UrpStreamEvent>,
    reconstructed: Arc<Mutex<Option<serde_json::Value>>>,
) -> AppResult<()> {
    while let Some(event) = rx.recv().await {
        if let Some(value) = reconstructed_from_response_done(&event) {
            *reconstructed.lock().await = Some(value);
        }
        let _ = tx.send(event).await;
    }
    Ok(())
}
