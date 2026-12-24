//! Reads the answer of an upstream as URP events, whatever transport carries it.
//!
//! The accounts of a stream (first token, usage, model, end) are kept here, off the events. A
//! decoder only translates.

use crate::config::ProviderType;
use crate::error::{AppError, AppResult};
use crate::payload;
use crate::payload::sse::{FrameData, Frames, SseError};
use crate::upstream_websocket::native;
use crate::urp::{
    ApiError, Delta, EventKind, FinishReason, Kind, Node, Reasoning, Response, Status, StreamEvent,
    Usage,
    codec::{DecodeStream, stream},
};
use axum::http::StatusCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// Where the native frames come from.
pub(crate) enum Source {
    Sse(Box<Frames>),
    /// Event names and bodies of one turn on a shared socket.
    Socket {
        frames: mpsc::Receiver<AppResult<(String, String)>>,
        idle_ms: u64,
    },
    /// One stream on the shared socket to another Monoize.
    Remote {
        stream: Box<native::Stream>,
        idle_ms: u64,
    },
    /// Frames that the gateway made itself.
    Local(std::vec::IntoIter<String>),
}

enum SourceError {
    Idle(AppError),
    Broken(AppError),
}

impl Source {
    pub(crate) fn http(upstream: ProviderType, response: reqwest::Response, idle_ms: u64) -> Self {
        let response = match upstream {
            // Gemini sends an array when nobody asks for SSE, and some gateways always do.
            ProviderType::Gemini => payload::sse::into_sse(response),
            _ => response,
        };
        Self::Sse(Box::new(Frames::new(response, idle_ms, false)))
    }

    async fn next(&mut self) -> Result<Option<(Option<String>, FrameData)>, SourceError> {
        match self {
            Self::Sse(frames) => match frames.next().await {
                // `message` is what SSE calls a frame without a name.
                Ok(frame) => Ok(frame.map(|frame| {
                    let name = (frame.event != "message").then_some(frame.event);
                    (name, frame.data)
                })),
                Err(error @ SseError::Idle(_)) => Err(SourceError::Idle(error.into_app())),
                Err(error) => Err(SourceError::Broken(error.into_app())),
            },
            Self::Socket { frames, idle_ms } => {
                let idle = Duration::from_millis((*idle_ms).max(1));
                match tokio::time::timeout(idle, frames.recv()).await {
                    Ok(frame) => frame
                        .transpose()
                        .map(|frame| frame.map(|(name, text)| (Some(name), text.into())))
                        .map_err(SourceError::Broken),
                    Err(_) => Err(SourceError::Idle(AppError::new(
                        StatusCode::GATEWAY_TIMEOUT,
                        "upstream_websocket_delivery_unknown",
                        format!("upstream stream idle for {idle_ms}ms without data"),
                    ))),
                }
            }
            Self::Remote { stream, idle_ms } => match stream.next(*idle_ms).await {
                Ok(frame) => Ok(frame.map(|frame| (None, FrameData::Json(Ok(frame))))),
                Err(error) if error.status == StatusCode::GATEWAY_TIMEOUT => {
                    Err(SourceError::Idle(error))
                }
                Err(error) => Err(SourceError::Broken(error)),
            },
            Self::Local(frames) => Ok(frames.next().map(|text| (None, text.into()))),
        }
    }
}

/// Milliseconds from the request to the first frame. The feeder of a socket shares it, because a
/// peer gateway can report that it held the frame back.
#[derive(Debug)]
pub(crate) struct FirstFrame(AtomicU64);

impl Default for FirstFrame {
    fn default() -> Self {
        Self(AtomicU64::new(u64::MAX))
    }
}

impl FirstFrame {
    /// The earliest report wins.
    pub(crate) fn observe(&self, ms: u64) {
        self.0.fetch_min(ms, Ordering::Relaxed);
    }

    pub(crate) fn ms(&self) -> Option<u64> {
        Some(self.0.load(Ordering::Relaxed)).filter(|ms| *ms != u64::MAX)
    }
}

/// How the upstream ended its stream.
#[derive(Debug, Clone)]
pub(crate) enum Ending {
    Done {
        status: Status,
        finish: Option<FinishReason>,
        error: Option<ApiError>,
    },
    Error(ApiError),
}

/// What the gateway settles and logs a stream by.
#[derive(Debug, Default)]
pub(crate) struct Meter {
    pub(crate) first_token_ms: Option<u64>,
    /// The model that the upstream says answered.
    pub(crate) model: Option<String>,
    /// Set when a fallback answered, see `Head::requested_model`.
    pub(crate) requested_model: Option<String>,
    pub(crate) usage: Option<Usage>,
    /// Bytes of the visible answer, to estimate the usage of a stream that reported none.
    pub(crate) text_bytes: u64,
    /// The native name of the last frame.
    pub(crate) last_frame: Option<String>,
    pub(crate) ending: Option<Ending>,
}

impl Meter {
    /// The accounts of a complete response.
    pub(crate) fn of(response: &Response) -> Self {
        let Response { head, end, .. } = response;
        Self {
            model: Some(head.model.clone()).filter(|model| !model.is_empty()),
            requested_model: head.requested_model.clone(),
            usage: end.usage.clone(),
            ending: Some(Ending::Done {
                status: end.status.clone(),
                finish: end.finish.clone(),
                error: end.error.clone(),
            }),
            ..Self::default()
        }
    }

    /// The error that ended the answer, wherever the protocol puts it.
    pub(crate) fn failure(&self) -> Option<&ApiError> {
        match self.ending.as_ref()? {
            Ending::Error(error) => Some(error),
            Ending::Done { status, error, .. } => {
                error.as_ref().filter(|_| *status == Status::Failed)
            }
        }
    }

    fn observe(&mut self, events: &[StreamEvent], started_at: Instant) {
        for event in events {
            if self.first_token_ms.is_none() && is_token(&event.kind) {
                self.first_token_ms = Some(elapsed_ms(started_at));
            }
            match &event.kind {
                EventKind::Start { head } | EventKind::Progress { head }
                    if !head.model.is_empty() =>
                {
                    self.model = Some(head.model.clone());
                    // A later head can leave it out, and the fallback still answered.
                    if head.requested_model.is_some() {
                        self.requested_model.clone_from(&head.requested_model);
                    }
                }
                EventKind::NodeDelta {
                    delta: Delta::Text { text, .. },
                    ..
                } => self.text_bytes += payload::text_len(text) as u64,
                EventKind::Usage { usage } => self.usage = Some((**usage).clone()),
                EventKind::Done { end, .. } => {
                    if end.usage.is_some() {
                        self.usage.clone_from(&end.usage);
                    }
                    self.ending = Some(Ending::Done {
                        status: end.status.clone(),
                        finish: end.finish.clone(),
                        error: end.error.clone(),
                    });
                }
                EventKind::Error { error } => self.ending = Some(Ending::Error((**error).clone())),
                _ => {}
            }
        }
        if let Some(name) = events
            .first()
            .and_then(|event| event.frame.as_ref()?.name.as_ref())
        {
            self.last_frame = Some(name.clone());
        }
    }
}

enum Feed {
    Native {
        source: Source,
        decoder: Box<dyn DecodeStream + Send>,
    },
    /// A complete response for a client that wants a stream.
    Replay(std::vec::IntoIter<Vec<StreamEvent>>),
}

/// The native frames of one response, as events.
pub(crate) struct EventReader {
    feed: Feed,
    started_at: Instant,
    first_frame: Arc<FirstFrame>,
    meter: Meter,
}

impl EventReader {
    pub(crate) fn new(
        source: Source,
        decoder: Box<dyn DecodeStream + Send>,
        started_at: Instant,
        first_frame: Arc<FirstFrame>,
    ) -> Self {
        Self {
            feed: Feed::Native { source, decoder },
            started_at,
            first_frame,
            meter: Meter::default(),
        }
    }

    pub(crate) fn replay(response: Response, started_at: Instant) -> Self {
        Self {
            feed: Feed::Replay(stream::replay(response).into_iter()),
            started_at,
            first_frame: Arc::default(),
            meter: Meter::default(),
        }
    }

    pub(crate) fn first_frame_ms(&self) -> Option<u64> {
        self.first_frame.ms()
    }

    /// Lets go of the upstream and keeps the accounts.
    pub(crate) fn into_meter(self) -> Meter {
        self.meter
    }

    /// The events of the next native frame, or `None` after the end.
    ///
    /// An upstream that closes in good order but too early ends in an `Error` event, which the
    /// client gets as a native error. A connection that broke is an `Err`, and the connection of
    /// the client has to break as well.
    pub(crate) async fn next(&mut self) -> AppResult<Option<Vec<StreamEvent>>> {
        if self.meter.ending.is_some() {
            return Ok(None);
        }
        let events = match &mut self.feed {
            Feed::Replay(batches) => {
                let Some(events) = batches.next() else {
                    return Ok(None);
                };
                self.first_frame.observe(elapsed_ms(self.started_at));
                events
            }
            Feed::Native { source, decoder } => match source.next().await {
                Ok(Some((name, data))) => {
                    self.first_frame.observe(elapsed_ms(self.started_at));
                    if data.is_done() {
                        decoder.finish()
                    } else {
                        let data = data
                            .into_json()
                            .map_err(|(error, _)| SseError::Decode(error).into_app())?;
                        decoder.push(name.as_deref(), data)
                    }
                }
                Ok(None) => decoder.finish(),
                Err(SourceError::Idle(error)) => finish_idle(decoder.as_mut()).ok_or(error)?,
                Err(SourceError::Broken(error)) => return Err(error),
            },
        };
        self.meter.observe(&events, self.started_at);
        Ok(Some(events))
    }

    /// Reads to the end, for a client that did not ask for a stream.
    pub(crate) async fn collect(&mut self) -> AppResult<Result<Response, Box<ApiError>>> {
        let mut kept = Vec::new();
        while let Some(events) = self.next().await? {
            // The end repeats every node, so nothing has to pile up on the way there.
            kept.extend(events.into_iter().filter(|event| {
                matches!(
                    event.kind,
                    EventKind::Start { .. }
                        | EventKind::Progress { .. }
                        | EventKind::Usage { .. }
                        | EventKind::Done { .. }
                        | EventKind::Error { .. }
                )
            }));
        }
        Ok(stream::collect(kept))
    }
}

/// Some providers finish the answer and then leave the connection open.
fn finish_idle(decoder: &mut dyn DecodeStream) -> Option<Vec<StreamEvent>> {
    let events = decoder.finish();
    let mut kinds = events.iter().map(|event| &event.kind);
    kinds
        .any(|kind| matches!(kind, EventKind::Done { .. }))
        .then_some(events)
}

fn elapsed_ms(since: Instant) -> u64 {
    since.elapsed().as_millis() as u64
}

/// Whether the event is output of the model, and not only a sign of life.
fn is_token(kind: &EventKind) -> bool {
    match kind {
        EventKind::NodeStart { node, .. } => match &node.kind {
            Kind::ToolCall(_) | Kind::BuiltinCall(_) => true,
            Kind::Reasoning(reasoning) => reasoning.sealed.is_some(),
            _ => false,
        },
        EventKind::NodeDelta { delta, .. } => match delta {
            Delta::Text { text, .. }
            | Delta::Reasoning { text, .. }
            | Delta::Arguments { text }
            | Delta::Transcript { text } => !text.is_empty(),
            Delta::Sealed { .. } | Delta::Preview { .. } | Delta::Recording { .. } => true,
            Delta::ReasoningPartDone { .. }
            | Delta::Signature { .. }
            | Delta::Generated { .. }
            | Delta::Summary { .. }
            | Delta::Opaque { .. } => false,
        },
        EventKind::NodeDone { node, .. } => holds_token(node),
        EventKind::Done { output, .. } => output.iter().any(|entry| holds_token(&entry.node)),
        _ => false,
    }
}

fn holds_token(node: &Node) -> bool {
    match &node.kind {
        Kind::Text(text) => !text.text.is_empty(),
        Kind::Refusal(refusal) => !refusal.text.is_empty(),
        Kind::Reasoning(Reasoning {
            text,
            summary,
            sealed,
            ..
        }) => {
            let mut parts = text.iter().chain(summary);
            sealed.is_some() || parts.any(|part| !part.text.is_empty())
        }
        Kind::Media(_) | Kind::ToolCall(_) | Kind::BuiltinCall(_) => true,
        Kind::Opaque(opaque) => opaque.name.ends_with("_call"),
        Kind::ToolResult(_)
        | Kind::BuiltinResult(_)
        | Kind::ConfigUpdate(_)
        | Kind::Compaction(_)
        | Kind::Empty => false,
    }
}
