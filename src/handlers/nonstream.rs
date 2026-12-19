mod codec;
mod exchange;
mod prepare;
mod reply;
mod run;
mod settle;
mod websocket;

use super::*;

pub(super) use codec::{
    UpstreamEncoding, decode_response_from_provider, encode_request_for_provider,
    encode_request_for_provider_with_consume, encode_response_for_downstream,
    encode_upstream_request, responses_request_echo_for_attempt, upstream_encode_error,
};
pub(super) use prepare::{shape_request_for_attempt, shape_upstream_request};
pub(super) use websocket::upstream_ws_target;

pub(super) struct AdmittedRequestTaskState {
    started_at: std::time::Instant,
    admitted: std::sync::atomic::AtomicBool,
    is_stream: std::sync::atomic::AtomicBool,
    client_gone: std::sync::atomic::AtomicBool,
    attempt: std::sync::Mutex<Option<MonoizeAttempt>>,
    pending_guard: std::sync::Mutex<Option<PendingRequestLogGuard>>,
}

impl AdmittedRequestTaskState {
    pub(super) fn new(started_at: std::time::Instant) -> Self {
        Self {
            started_at,
            admitted: std::sync::atomic::AtomicBool::new(false),
            is_stream: std::sync::atomic::AtomicBool::new(false),
            client_gone: std::sync::atomic::AtomicBool::new(false),
            attempt: std::sync::Mutex::new(None),
            pending_guard: std::sync::Mutex::new(None),
        }
    }

    pub(super) fn mark_client_gone(&self) {
        self.client_gone
            .store(true, std::sync::atomic::Ordering::Release);
    }

    pub(super) fn client_gone(&self) -> bool {
        self.client_gone.load(std::sync::atomic::Ordering::Acquire)
    }

    pub(super) fn set_stream(&self, is_stream: bool) {
        self.is_stream
            .store(is_stream, std::sync::atomic::Ordering::Release);
    }

    pub(super) fn started_at(&self) -> std::time::Instant {
        self.started_at
    }

    pub(super) fn retain_pending_guard(&self, guard: Option<PendingRequestLogGuard>) {
        let admitted = guard.is_some();
        *self.pending_guard.lock().unwrap_or_else(|e| e.into_inner()) = guard;
        self.admitted
            .store(admitted, std::sync::atomic::Ordering::Release);
    }

    pub(super) fn set_attempt(&self, attempt: &MonoizeAttempt) {
        *self.attempt.lock().unwrap_or_else(|e| e.into_inner()) = Some(attempt.clone());
    }

    pub(super) fn terminal_snapshot(
        &self,
    ) -> Option<(std::time::Instant, bool, Option<MonoizeAttempt>)> {
        if !self.admitted.load(std::sync::atomic::Ordering::Acquire) {
            return None;
        }
        Some((
            self.started_at,
            self.is_stream.load(std::sync::atomic::Ordering::Acquire),
            self.attempt
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
        ))
    }
}

/// Threshold above which a non-final `PristineRequest` retry backup is stored
/// as compact zstd-compressed JSON instead of a full cloned `UrpRequest` tree.
/// Never opens per-request tempfiles or spawns blocking threads on Attempt #1.
const RETRY_BACKUP_COMPRESS_THRESHOLD: usize = 32 * 1024;

/// Holds the pristine pre-transform `UrpRequest` across retryable upstream
/// attempts without cloning huge AST trees or opening per-request tempfiles on
/// Attempt #1. The final slot moves the request directly; earlier slots keep
/// small requests inline and larger ones as zstd-compressed compact JSON until
/// first output / decode clears the backup immediately.
pub(super) struct PristineRequest {
    state: PristineRequestState,
}

struct CompressedRequestBackup {
    bytes: Box<[u8]>,
    /// Preserve non-serialized runtime context across restore.
    context: urp::RequestContext,
}

enum PristineRequestState {
    Empty,
    InMemory(Box<urp::UrpRequest>),
    Compressed(Box<CompressedRequestBackup>),
}

impl PristineRequest {
    pub(super) fn new(req: urp::UrpRequest) -> Self {
        Self {
            state: PristineRequestState::InMemory(Box::new(req)),
        }
    }

    pub(super) fn clear(&mut self) {
        self.state = PristineRequestState::Empty;
    }

    /// Returns the request for one upstream attempt slot (FP6j-2). The final
    /// slot moves the request out directly; earlier slots retain a compact
    /// in-memory backup (cloned if small, zstd-compressed JSON if larger).
    pub(super) async fn take_for_slot(&mut self, final_slot: bool) -> AppResult<urp::UrpRequest> {
        let current = std::mem::replace(&mut self.state, PristineRequestState::Empty);
        match current {
            PristineRequestState::Empty => {
                unreachable!("only the final attempt slot takes the pristine request")
            }
            PristineRequestState::InMemory(req) => {
                if final_slot {
                    return Ok(*req);
                }
                let est_bytes = estimate_urp_request_bytes(&req);
                if est_bytes <= RETRY_BACKUP_COMPRESS_THRESHOLD {
                    let cloned = (*req).clone();
                    self.state = PristineRequestState::InMemory(req);
                    return Ok(cloned);
                }
                let context = req.context.clone();
                let json = serde_json::to_vec(&*req).map_err(|error| {
                    AppError::new(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "request_backup_failed",
                        error.to_string(),
                    )
                })?;
                let compressed = zstd::bulk::compress(&json, 1)
                    .map_err(|error| {
                        AppError::new(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "request_backup_failed",
                            error.to_string(),
                        )
                    })?
                    .into_boxed_slice();
                drop(json);
                self.state = PristineRequestState::Compressed(Box::new(CompressedRequestBackup {
                    bytes: compressed,
                    context,
                }));
                Ok(*req)
            }
            PristineRequestState::Compressed(backup) => {
                let json = zstd::stream::decode_all(&backup.bytes[..]).map_err(|error| {
                    AppError::new(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "request_backup_restore_failed",
                        error.to_string(),
                    )
                })?;
                let mut restored: urp::UrpRequest =
                    serde_json::from_slice(&json).map_err(|error| {
                        AppError::new(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "request_backup_restore_failed",
                            error.to_string(),
                        )
                    })?;
                drop(json);
                restored.context = backup.context.clone();
                if !final_slot {
                    self.state = PristineRequestState::Compressed(backup);
                }
                Ok(restored)
            }
        }
    }
}

fn estimate_urp_request_bytes(req: &urp::UrpRequest) -> usize {
    let mut total = req.model.len() + 256;
    for node in &req.input {
        if total > RETRY_BACKUP_COMPRESS_THRESHOLD {
            return total;
        }
        total = total.saturating_add(match node {
            urp::Node::Text { content, .. } | urp::Node::Refusal { content, .. } => {
                content.len() + 64
            }
            urp::Node::ToolCall {
                name, arguments, ..
            } => name.len() + arguments.len() + 64,
            urp::Node::ToolResult { content, .. } => content
                .iter()
                .map(|part| match part {
                    urp::ToolResultContent::Text { text, .. } => text.len() + 32,
                    urp::ToolResultContent::Image {
                        source: urp::ImageSource::Base64 { data, .. },
                        ..
                    } => data.len() + 32,
                    urp::ToolResultContent::Image {
                        source: urp::ImageSource::Url { url, .. },
                        ..
                    } => url.len() + 32,
                    urp::ToolResultContent::File {
                        source: urp::FileSource::Base64 { data, .. },
                        ..
                    } => data.len() + 32,
                    urp::ToolResultContent::File {
                        source: urp::FileSource::Text { text },
                        ..
                    } => text.len() + 32,
                    _ => 128,
                })
                .fold(64usize, usize::saturating_add),
            urp::Node::Reasoning {
                content, summary, ..
            } => {
                content.as_deref().map_or(0, str::len) + summary.as_deref().map_or(0, str::len) + 64
            }
            urp::Node::Image {
                source: urp::ImageSource::Base64 { data, .. },
                ..
            } => data.len() + 64,
            urp::Node::Image {
                source: urp::ImageSource::Url { url, .. },
                ..
            } => url.len() + 64,
            urp::Node::Audio {
                source: urp::AudioSource::Base64 { data, .. },
                ..
            } => data.len() + 64,
            urp::Node::File {
                source: urp::FileSource::Base64 { data, .. },
                ..
            } => data.len() + 64,
            urp::Node::File {
                source: urp::FileSource::Text { text },
                ..
            } => text.len() + 64,
            _ => 128,
        });
    }
    if total <= RETRY_BACKUP_COMPRESS_THRESHOLD
        && let Some(tools) = &req.tools
    {
        total = total.saturating_add(upstream::counted_json_len(tools).unwrap_or(usize::MAX));
    }
    if total <= RETRY_BACKUP_COMPRESS_THRESHOLD && !req.extra_body.is_empty() {
        total =
            total.saturating_add(upstream::counted_json_len(&req.extra_body).unwrap_or(usize::MAX));
    }
    total
}

/// FP6j-2: once the attempt's input nodes are encoded into the upstream body,
/// only a capture dump still reads them; upstream response decoding reads
/// tools, context, extra body, and model only.
pub(super) fn release_encoded_input(req: &mut urp::UrpRequest, capture: &RequestCaptureContext) {
    if capture.session.is_none() {
        req.input = Vec::new();
    }
}

pub(super) fn find_pending_request_envelope_extra(
    input: &[urp::Node],
) -> Option<HashMap<String, Value>> {
    input.iter().find_map(|node| match node {
        urp::Node::NextDownstreamEnvelopeExtra { extra_body } if !extra_body.is_empty() => {
            Some(extra_body.clone())
        }
        _ => None,
    })
}

pub(super) async fn execute_nonstream_typed_with_validator(
    inputs: NonstreamRequest<'_>,
    req: urp::UrpRequest,
    client_session_id: Option<String>,
    response_validator: Option<fn(&urp::UrpResponse) -> AppResult<()>>,
) -> AppResult<(urp::UrpResponse, String)> {
    let downstream = inputs.downstream;
    let (resp, logical_model, (), _) = execute_nonstream(
        inputs,
        req,
        client_session_id,
        response_validator.is_none(),
        |resp, logical_model| match response_validator {
            Some(validate) => validate(resp),
            None => encode_response_for_downstream(downstream, resp, logical_model).map(|_| ()),
        },
    )
    .await?;
    Ok((resp, logical_model))
}

pub(super) async fn forward_nonstream_typed_with_task_state(
    inputs: NonstreamRequest<'_>,
    mut req: urp::UrpRequest,
    client_session_id: Option<String>,
) -> AppResult<(Value, crate::error::ForwardedHeaders)> {
    let downstream = inputs.downstream;
    let downstream_model = req.context.downstream_model.take();
    let (_, _, body, forwarded_headers) = execute_nonstream(
        inputs,
        req,
        client_session_id,
        true,
        |resp, logical_model| {
            encode_response_for_downstream(
                downstream,
                resp,
                downstream_model.as_deref().unwrap_or(logical_model),
            )
        },
    )
    .await?;
    Ok((body, forwarded_headers))
}

/// Request-scoped inputs of one non-stream execution.
pub(super) struct NonstreamRequest<'a> {
    pub(super) state: &'a AppState,
    pub(super) auth: &'a crate::auth::AuthResult,
    pub(super) max_multiplier: Option<Multiplier>,
    pub(super) downstream: DownstreamProtocol,
    pub(super) request_id: Option<String>,
    pub(super) request_ip: Option<String>,
    pub(super) capture: RequestCaptureContext,
    pub(super) task_state: Option<&'a AdmittedRequestTaskState>,
    /// Downstream request headers. Admission reads them once for the upstream
    /// WebSocket transport identity, then drops them.
    pub(super) headers: Option<HeaderMap>,
}

/// Runs routing, upstream attempts, response transforms, and billing for one
/// non-stream request. `accept` runs on the final (history-decorated)
/// response before billing; its error fails the request and its value is
/// returned with the response (FP6k.1a). The last tuple member is the SE1d
/// header set of the serving attempt.
async fn execute_nonstream<T>(
    inputs: NonstreamRequest<'_>,
    req: urp::UrpRequest,
    client_session_id: Option<String>,
    strip_foreign_response: bool,
    accept: impl Fn(&urp::UrpResponse, &str) -> AppResult<T>,
) -> AppResult<(urp::UrpResponse, String, T, crate::error::ForwardedHeaders)> {
    let mut run =
        NonstreamRun::admit(inputs, req, client_session_id, strip_foreign_response).await?;
    while let Some(mut slot) = run.attempts.next(run.inputs.state).await {
        match run
            .try_channel(&mut slot.attempt, slot.position, &accept)
            .await?
        {
            TryOutcome::Served(served) => {
                return Ok((
                    served.resp,
                    run.logical_model,
                    served.accepted,
                    served.forwarded_headers,
                ));
            }
            TryOutcome::Failed {
                error,
                failure_class,
            } => {
                run.attempts
                    .fail(run.inputs.state, slot, &error, failure_class)
                    .await;
            }
        }
    }
    Err(run.finish_exhausted().await)
}

/// One admitted non-stream request: its inputs, what admission resolved, and
/// the bookkeeping carried from one upstream try to the next.
struct NonstreamRun<'a> {
    inputs: NonstreamRequest<'a>,
    /// XTRA-5a; the Image API opts out because it reads response extras.
    strip_foreign_response: bool,
    started_at: std::time::Instant,
    logical_model: String,
    transform_match_model: String,
    reasoning_effort: Option<urp::ReasoningEffort>,
    /// Held until the run ends: its drop writes the fallback terminal log
    /// unless a terminal log was claimed. `None` when the task state holds it.
    _pending_request_log_guard: Option<PendingRequestLogGuard>,
    /// The suffix-normalized request every try re-derives its transformed
    /// request from; the final slot or a decoded response takes it (FP6j-2).
    original_req: PristineRequest,
    history_context: Option<responses_history::HistoryContext>,
    /// Client identity of the upstream WebSocket scope, read at admission.
    ws_identity: websocket::WsIdentity,
    attempts: AttemptDriver,
}

/// A settled response, the caller's `accept` value, and the SE1d headers of
/// the serving attempt.
struct Served<T> {
    resp: urp::UrpResponse,
    accepted: T,
    forwarded_headers: crate::error::ForwardedHeaders,
}

/// How one upstream try ended when it did not end the request.
enum TryOutcome<T> {
    Served(Box<Served<T>>),
    Failed {
        error: AppError,
        failure_class: Option<RetryableFailureClass>,
    },
}

/// One upstream try on one Channel slot, from request encoding to its reply.
struct AttemptCall {
    slot: AttemptPosition,
    /// The transformed request. Its input nodes are released once encoded
    /// unless a capture session still reads them (FP6j-2).
    req: urp::UrpRequest,
    transport: exchange::Transport,
    path: String,
    /// STR3t echo inserted into the final response.
    responses_echo: Option<Value>,
    transform_plan: crate::transforms::TransformPlan,
    capture_transform_chain: Value,
    /// RCD-D6/RCD-D6a capture `upstream_request`; set only for a capture session.
    capture_upstream_request: Option<Value>,
    /// SE1d `FWD` of the upstream reply.
    forwarded_headers: crate::error::ForwardedHeaders,
    /// Stored continuation and input dispatch of the try.
    continuation: TryContinuation,
}
