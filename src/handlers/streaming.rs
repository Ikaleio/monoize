use super::*;
use crate::error::ForwardedHeaders;
use crate::urp::stream_decode::UpstreamEventStream;
use crate::urp::stream_encode::{StreamEncodeOptions, replay_urp_response};
use futures_util::StreamExt;

mod errors;
mod forward;
mod live;
mod live_settle;
mod live_task;
mod stages;
mod synthetic;

use errors::*;
pub(super) use errors::{normalize_outcome_error, pre_output_error_status};
use forward::*;
pub(super) use forward::{StreamForwardRequest, forward_stream_typed};
use live::*;
use live_settle::*;
pub(super) use stages::retain_reconstructed_urp_response;
use stages::*;
use synthetic::*;

enum StreamUpstreamSource {
    Http(Box<reqwest::Response>),
    ResponsesWebSocket {
        source: Box<crate::upstream_websocket::ResponsesWsTurnSource>,
        turn: Box<crate::upstream_websocket::ResponsesWsTurn>,
    },
    /// WS2c/WS6: synthetic Responses frames for a warmup without an upstream.
    LocalFrames(Vec<String>),
}

type ForwardEventStream = futures_util::stream::Map<
    tokio_stream::wrappers::ReceiverStream<Event>,
    fn(Event) -> Result<Event, std::convert::Infallible>,
>;

fn event_ok(event: Event) -> Result<Event, std::convert::Infallible> {
    Ok(event)
}

fn receiver_event_stream(rx: mpsc::Receiver<Event>) -> ForwardEventStream {
    tokio_stream::wrappers::ReceiverStream::new(rx)
        .map(event_ok as fn(Event) -> Result<Event, std::convert::Infallible>)
}

/// WS5a: the final encoded body of a generated Responses attempt requests
/// encrypted reasoning, whatever the request transforms did to `include`.
fn enforce_ws_encrypted_include(
    turn: Option<&crate::upstream_websocket::ResponsesWsTurn>,
    provider_type: ProviderType,
    body: &mut Value,
) {
    if provider_type != ProviderType::Responses
        || turn.is_none_or(|turn| turn.warmup || !turn.encrypted_include_added)
    {
        return;
    }
    let Some(object) = body.as_object_mut() else {
        return;
    };
    let include = object.entry("include").or_insert(Value::Null);
    if !include.is_array() {
        *include = Value::Array(Vec::new());
    }
    if let Some(values) = include.as_array_mut()
        && !values
            .iter()
            .any(|value| value.as_str() == Some("reasoning.encrypted_content"))
    {
        values.push(Value::String("reasoning.encrypted_content".to_string()));
    }
}

/// FP4h: the single transition from "no downstream response yet" to committed
/// SSE headers. Cloned into the forwarding task and every attempt.
#[derive(Clone)]
pub(super) struct StreamCommit {
    sender:
        Arc<std::sync::Mutex<Option<tokio::sync::oneshot::Sender<AppResult<ForwardedHeaders>>>>>,
    downstream_gone: Arc<std::sync::atomic::AtomicBool>,
}

/// RL1h-1: sets the flag when the waiting handler or the returned response body
/// is dropped. The forwarding task feeds an internal channel, whose open state
/// says nothing about the real client.
struct DownstreamLifetime(Arc<std::sync::atomic::AtomicBool>);

impl Drop for DownstreamLifetime {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Release);
    }
}

impl StreamCommit {
    /// RL1h-1: whether the real downstream response body has gone away.
    fn downstream_gone(&self) -> bool {
        self.downstream_gone
            .load(std::sync::atomic::Ordering::Acquire)
    }

    /// Commits the SSE headers. Later calls have no effect (SE1d).
    fn accept(&self, headers: ForwardedHeaders) {
        if let Some(tx) = self.take_sender() {
            let _ = tx.send(Ok(headers));
        }
    }

    /// Returns `err` to the caller when the headers were already committed,
    /// so it can render the in-stream error instead (SE2).
    fn reject(&self, err: AppError) -> Option<AppError> {
        match self.take_sender() {
            Some(tx) => {
                let _ = tx.send(Err(err));
                None
            }
            None => Some(err),
        }
    }

    fn take_sender(&self) -> Option<tokio::sync::oneshot::Sender<AppResult<ForwardedHeaders>>> {
        self.sender
            .lock()
            .expect("commit lock is never poisoned")
            .take()
    }
}

#[cfg(test)]
#[path = "stream_terminal_tests.rs"]
mod stream_terminal_tests;

pub(super) enum StreamFraming {
    Sse(&'static [u8]),
    GeminiJsonArray,
}

/// FP4e/FP4h: runs `forwarding` in its own task and answers once the first
/// upstream attempt is accepted or the request has failed. A failure before
/// the commit becomes a native JSON error; after it, an in-stream error.
/// The forwarding task writes directly into `tx`, avoiding an intermediate
/// relay task and channel.
pub(super) async fn commit_forward_event_stream<F>(
    downstream: DownstreamProtocol,
    request_id: Option<String>,
    framing: StreamFraming,
    forwarding: impl FnOnce(StreamCommit, mpsc::Sender<Event>) -> F + Send + 'static,
) -> AppResult<Response>
where
    F: Future<Output = Result<(), (AppError, mpsc::Sender<Event>)>> + Send + 'static,
{
    let first_delivery = std::time::Instant::now();
    let (commit_tx, commit_rx) = tokio::sync::oneshot::channel();
    let downstream_gone = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let lifetime = DownstreamLifetime(downstream_gone.clone());
    let commit = StreamCommit {
        sender: Arc::new(std::sync::Mutex::new(Some(commit_tx))),
        downstream_gone,
    };
    let (tx, rx) = mpsc::channel::<Event>(8);
    let spawn_commit = commit.clone();
    crate::payload::spawn(async move {
        // Move the sole `tx` into `forwarding` so dropping it after the stream
        // ends closes downstream SSE EOF immediately, before settlement runs.
        match Box::pin(forwarding(spawn_commit, tx)).await {
            Ok(()) => {
                commit.accept(Vec::new());
            }
            Err((err, tx)) => {
                let Some(err) = commit.reject(err) else {
                    return;
                };
                Box::pin(emit_stream_error_if_needed(
                    downstream,
                    &err,
                    request_id.as_deref(),
                    false,
                    &tx,
                    None,
                ))
                .await;
            }
        }
    });
    let forwarded_headers = commit_rx.await.map_err(|_| {
        AppError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "task_panic",
            "stream forwarding task ended before commit",
        )
        .with_type("server_error")
    })??;
    let mut response = match framing {
        StreamFraming::Sse(keep_alive) => {
            crate::payload::sse::channel_response(rx, keep_alive, lifetime, move || {
                metrics::histogram!("monoize_stream_first_body_event_seconds")
                    .record(first_delivery.elapsed().as_secs_f64());
            })
        }
        StreamFraming::GeminiJsonArray => {
            let mut first_delivery = Some(first_delivery);
            let body = receiver_event_stream(rx).map(move |event| {
                let _lifetime = &lifetime;
                if let Some(start) = first_delivery.take() {
                    metrics::histogram!("monoize_stream_first_body_event_seconds")
                        .record(start.elapsed().as_secs_f64());
                }
                event
            });
            crate::payload::sse::json_array_response(body)
        }
    };
    crate::error::append_forwarded_headers(&mut response, forwarded_headers);
    Ok(response)
}
