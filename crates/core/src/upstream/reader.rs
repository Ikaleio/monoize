//! Reads the answer of an upstream as URP events, whatever transport carries it.
//!
//! The accounts of a stream (first token, usage, model, end) are kept here, off the events. A
//! decoder only translates.

use crate::capture::CallSlot;
use crate::config::ProviderType;
use crate::error::{AppError, AppResult};
use crate::monoize_routing::DisconnectMode;
use crate::payload;
use crate::payload::sse::{FrameData, Frames, SseError};
use crate::upstream_websocket::native;
use crate::urp::{
    ApiError, Delta, EventKind, FinishReason, Kind, Media, Medium, Node, Reasoning, Response,
    Source as MediaSource, Status, StreamEvent, Usage,
    codec::{DecodeStream, stream},
};
use axum::http::StatusCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, watch};

/// How long an upstream that was asked to stop may take to say what the answer cost.
const FAREWELL: Duration = Duration::from_secs(3);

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

type Arrived = Result<Option<(Option<String>, FrameData)>, SourceError>;

impl Source {
    pub(crate) fn http(upstream: ProviderType, response: reqwest::Response, idle_ms: u64) -> Self {
        let response = match upstream {
            // Gemini sends an array when nobody asks for SSE, and some gateways always do.
            ProviderType::Gemini => payload::sse::into_sse(response),
            _ => response,
        };
        Self::Sse(Box::new(Frames::new(response, idle_ms, false)))
    }

    /// Can be cancelled.
    async fn next(&mut self) -> Arrived {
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

    /// Asks the upstream to stop and to say what the answer cost. `false` when the transport has
    /// no way to ask: it can only be closed.
    fn leave(&mut self) -> bool {
        match self {
            // The feeder watches the client as well, and sends the interrupt.
            Self::Socket { .. } => true,
            Self::Remote { stream, .. } => stream.leave(),
            Self::Sse(_) | Self::Local(_) => false,
        }
    }
}

/// Watches the client during an answer.
struct Listener {
    gone: watch::Receiver<bool>,
    mode: DisconnectMode,
    /// Set once the client left: until when the upstream may still end the answer itself.
    farewell: Option<tokio::time::Instant>,
}

impl Listener {
    /// The next frame, or `None` when nobody needs one any more.
    async fn next(
        &mut self,
        source: &mut Source,
        meter: &Meter,
        has_answer: bool,
    ) -> Option<Arrived> {
        if !*self.gone.borrow() {
            tokio::select! {
                biased;
                arrived = source.next() => return Some(arrived),
                _ = self.gone.wait_for(|gone| *gone) => {}
            }
        }
        let farewell = *self.farewell.get_or_insert_with(|| {
            let now = tokio::time::Instant::now();
            if source.leave() { now + FAREWELL } else { now }
        });
        let is_enough = match self.mode {
            DisconnectMode::Exact if meter.is_counted => return None,
            DisconnectMode::Exact => false,
            DisconnectMode::Immediate if !has_answer => return None,
            DisconnectMode::Balanced => meter.knows_input(),
            DisconnectMode::Immediate => true,
        };
        let arrived = if !is_enough {
            source.next().await
        } else if tokio::time::Instant::now() < farewell {
            tokio::time::timeout_at(farewell, source.next())
                .await
                .ok()?
        } else {
            return None;
        };
        // The other Monoize ends a stream without a terminal event when its own mode lets it stop.
        let is_cut = matches!((&arrived, source), (Ok(None), Source::Remote { .. }));
        (!is_cut).then_some(arrived)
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
pub enum Ending {
    Done {
        status: Status,
        finish: Option<FinishReason>,
        error: Option<ApiError>,
    },
    Error(ApiError),
}

/// The text of a stream while it arrived from the upstream.
#[derive(Debug)]
struct Arrival {
    first: Instant,
    last: Instant,
    bytes: u64,
}

/// What the gateway settles and logs a stream by.
#[derive(Debug, Default)]
pub struct Meter {
    pub first_token_ms: Option<u64>,
    /// The model that the upstream says answered.
    pub model: Option<String>,
    /// Set when a fallback answered, see `Head::requested_model`.
    pub requested_model: Option<String>,
    /// The latest report, which can be far behind the answer.
    pub usage: Option<Usage>,
    /// How often the upstream reported usage.
    pub(crate) reports: u32,
    /// Whether the latest report covers all output that arrived.
    pub is_counted: bool,
    /// Bytes of the visible answer, to estimate the usage of a stream that reported none.
    pub text_bytes: u64,
    /// Bytes of reasoning and of arguments.
    pub other_bytes: u64,
    /// The nodes that can cost more than their tokens. The text of an answer does not have to
    /// outlive its delivery for them.
    pub billed: Vec<Node>,
    /// The native name of the last frame.
    pub last_frame: Option<String>,
    pub ending: Option<Ending>,
    /// The gateway stopped the answer because the client had left.
    pub is_cut: bool,
    arrival: Option<Arrival>,
}

impl Meter {
    /// Whether an upstream sent a long text faster than any model writes, so that it had held the
    /// text back instead of streaming it. In recorded streams, texts that were streamed came at
    /// 21 KB/s or less, and those that were held back at 200 KB/s or more.
    pub fn arrived_at_once(&self) -> bool {
        const MIN_BYTES: u64 = 1000;
        const BYTES_PER_SECOND: f64 = 50_000.0;
        self.arrival.as_ref().is_some_and(|text| {
            let seconds = text.last.duration_since(text.first).as_secs_f64();
            text.bytes >= MIN_BYTES && text.bytes as f64 >= seconds * BYTES_PER_SECOND
        })
    }

    fn note_arrival(&mut self, events: &[StreamEvent]) {
        let bytes: usize = events
            .iter()
            .map(|event| match &event.kind {
                EventKind::NodeDelta {
                    delta: Delta::Text { text, .. },
                    ..
                } => payload::text_len(text),
                _ => 0,
            })
            .sum();
        if bytes > 0 {
            let now = Instant::now();
            let arrival = self.arrival.get_or_insert(Arrival {
                first: now,
                last: now,
                bytes: 0,
            });
            arrival.last = now;
            arrival.bytes += bytes as u64;
        }
    }

    /// The accounts of a complete response.
    pub(crate) fn of(response: &Response) -> Self {
        let Response { head, output, end } = response;
        Self {
            billed: output.iter().filter_map(billable).collect(),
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

    fn knows_input(&self) -> bool {
        let input = self.usage.as_ref().and_then(|usage| usage.total().input);
        input.is_some_and(|input| input > 0)
    }

    /// Takes note of the events of one frame.
    fn observe(&mut self, events: &[StreamEvent], started_at: Instant) {
        let reports = self.reports;
        let mut has_output = false;
        for event in events {
            if is_token(&event.kind) {
                has_output = true;
                self.first_token_ms
                    .get_or_insert_with(|| elapsed_ms(started_at));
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
                EventKind::NodeDelta {
                    delta: Delta::Reasoning { text, .. } | Delta::Arguments { text },
                    ..
                } => self.other_bytes += payload::text_len(text) as u64,
                EventKind::NodeDone { node, .. } => {
                    self.count_summary(node);
                    self.billed.extend(billable(node));
                }
                EventKind::Usage { usage } => self.report(usage),
                EventKind::Done { output, end, .. } => {
                    self.billed = output
                        .iter()
                        .filter_map(|entry| {
                            if entry.index.is_none() {
                                self.count_summary(&entry.node);
                            }
                            billable(&entry.node)
                        })
                        .collect();
                    if let Some(usage) = &end.usage {
                        self.report(usage);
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
        if self.reports != reports {
            // A report in front of the output, like that of Messages, only counts the input.
            let output = self.usage.as_ref().and_then(|usage| usage.total().output);
            self.is_counted = self.first_token_ms.is_some() && output > Some(0);
        } else if has_output {
            self.is_counted = false;
        }
    }

    // A summary delta replaces, rather than appends to, a block. Count its final contents
    // once, whether it arrived in the start frame or in deltas. Both forms are output.
    fn count_summary(&mut self, node: &Node) {
        if let Kind::Compaction(block) = &node.kind {
            if let Some(text) = &block.summary {
                self.text_bytes += payload::text_len(text) as u64;
            }
            if let Some(state) = &block.sealed {
                self.text_bytes += payload::text_len(&state.value) as u64;
            }
        }
    }

    fn report(&mut self, usage: &Usage) {
        self.usage = Some(usage.clone());
        self.reports += 1;
    }
}

fn billable(node: &Node) -> Option<Node> {
    let media = match &node.kind {
        Kind::BuiltinCall(_) => return Some(node.clone()),
        Kind::Media(media) if media.generated.is_some() || media.medium == Medium::Image => media,
        _ => return None,
    };
    // Only the number and the facts of media matter for a price.
    let media = Media {
        medium: media.medium,
        source: MediaSource::Text {
            text: String::new(),
        },
        media_type: None,
        filename: None,
        title: None,
        context: None,
        detail: None,
        purpose: media.purpose,
        generated: media.generated.clone(),
        thought: media.thought,
    };
    Some(Node::new(node.role.clone(), Kind::Media(media.into())))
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
    listener: Option<Listener>,
    meter: Meter,
    /// Only for a socket. An HTTP body is recorded before anything parses it.
    calls: Option<CallSlot>,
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
            listener: None,
            meter: Meter::default(),
            calls: None,
        }
    }

    /// Stops the answer after `gone` turns true, as soon as `mode` allows.
    pub(crate) fn until_gone(mut self, gone: watch::Receiver<bool>, mode: DisconnectMode) -> Self {
        self.listener = Some(Listener {
            gone,
            mode,
            farewell: None,
        });
        self
    }

    pub(crate) fn recording(mut self, calls: Option<CallSlot>) -> Self {
        self.calls = calls;
        self
    }

    pub(crate) fn replay(response: Response, started_at: Instant) -> Self {
        Self {
            feed: Feed::Replay(stream::replay(response).into_iter()),
            started_at,
            first_frame: Arc::default(),
            listener: None,
            meter: Meter::default(),
            calls: None,
        }
    }

    pub(crate) fn first_frame_ms(&self) -> Option<u64> {
        self.first_frame.ms()
    }

    /// Whether the upstream reacted to the request. HTTP and another Monoize did so with their
    /// status, before there was a reader. A shared socket only does with its first frame.
    pub(crate) fn has_answer(&self) -> bool {
        let is_socket = matches!(
            self.feed,
            Feed::Native {
                source: Source::Socket { .. },
                ..
            }
        );
        !is_socket || self.first_frame.ms().is_some()
    }

    pub(crate) fn meter(&self) -> &Meter {
        &self.meter
    }

    /// Lets go of the upstream and keeps the accounts.
    pub(crate) fn into_meter(self) -> Meter {
        self.meter
    }

    /// The events of the next native frame, or `None` after the end. See [`Meter::is_cut`] for an
    /// end that the gateway made.
    ///
    /// An upstream that closes in good order but too early ends in an `Error` event, which the
    /// client gets as a native error. A connection that broke is an `Err`, and the connection of
    /// the client has to break as well.
    pub(crate) async fn next(&mut self) -> AppResult<Option<Vec<StreamEvent>>> {
        if self.meter.ending.is_some() || self.meter.is_cut {
            return Ok(None);
        }
        let has_answer = self.has_answer();
        let events = match &mut self.feed {
            Feed::Replay(batches) => {
                let Some(events) = batches.next() else {
                    return Ok(None);
                };
                self.first_frame.observe(elapsed_ms(self.started_at));
                events
            }
            Feed::Native { source, decoder } => {
                let arrived = match &mut self.listener {
                    Some(listener) => listener.next(source, &self.meter, has_answer).await,
                    None => Some(source.next().await),
                };
                let Some(arrived) = arrived else {
                    self.meter.is_cut = true;
                    return Ok(None);
                };
                match arrived {
                    Ok(Some((name, data))) => {
                        if let Some(call) = self.calls.as_ref().and_then(CallSlot::get) {
                            match &data {
                                FrameData::Text(text) => call.message_text(text),
                                FrameData::Json(Ok(value)) => call.message_json(value),
                                FrameData::Json(Err(_)) | FrameData::Bytes(_) => {}
                            }
                        }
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
                    Err(SourceError::Idle(error) | SourceError::Broken(error)) => {
                        finish_early(decoder.as_mut()).ok_or(error)?
                    }
                }
            }
        };
        // What the gateway replays itself says nothing about the upstream.
        let is_live = !matches!(
            self.feed,
            Feed::Replay(_)
                | Feed::Native {
                    source: Source::Local(_),
                    ..
                }
        );
        if is_live {
            self.meter.note_arrival(&events);
        }
        self.meter.observe(&events, self.started_at);
        Ok(Some(events))
    }

    /// Reads to the end, for a client that did not ask for a stream.
    pub(crate) async fn collect(
        &mut self,
        held: Vec<Vec<StreamEvent>>,
    ) -> AppResult<Result<Response, Box<ApiError>>> {
        let mut kept: Vec<_> = held.into_iter().flatten().collect();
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

/// Some providers finish the answer, and then leave the connection open or break it.
fn finish_early(decoder: &mut dyn DecodeStream) -> Option<Vec<StreamEvent>> {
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
            Kind::Compaction(block) => block.has_content(),
            _ => false,
        },
        EventKind::NodeDelta { delta, .. } => match delta {
            Delta::Text { text, .. }
            | Delta::Summary { text }
            | Delta::Reasoning { text, .. }
            | Delta::Arguments { text }
            | Delta::Transcript { text } => !text.is_empty(),
            Delta::Sealed { .. } | Delta::Preview { .. } | Delta::Recording { .. } => true,
            Delta::ReasoningPartDone { .. }
            | Delta::Signature { .. }
            | Delta::Generated { .. }
            | Delta::Opaque { .. } => false,
        },
        EventKind::NodeDone { node, .. } => holds_token(node),
        EventKind::Done { output, .. } => output.iter().any(|entry| holds_token(&entry.node)),
        _ => false,
    }
}

fn holds_token(node: &Node) -> bool {
    match &node.kind {
        Kind::Compaction(block) => block.has_content(),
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
        Kind::ToolResult(_) | Kind::BuiltinResult(_) | Kind::ConfigUpdate(_) | Kind::Empty => false,
    }
}
