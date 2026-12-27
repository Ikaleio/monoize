//! A capture as the request path sees it. Nothing in here waits: a piece goes into the queue of the
//! writer, or it is counted as missing.

use super::headers;
use super::queue::{Blob, Body, Call, Event, Gap, Job, Lane, Queue, Reason};
use crate::payload::{self, Spool};
use axum::http::{HeaderMap, StatusCode};
use bytes::Bytes;
use futures_util::{Stream, TryStreamExt as _};
use serde_json::Value;
use std::pin::Pin;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::task::{Context, Poll};
use std::time::Instant;

/// The capture of one request. It ends when the last clone is gone, so that an error which reaches
/// the client after the settlement is still part of it.
#[derive(Clone)]
pub(crate) struct Recorder(Arc<Recording>);

struct Recording {
    capture: u64,
    queue: Queue,
    started_at: Instant,
    max_bytes: usize,
    calls: AtomicU32,
    attempts: AtomicU32,
    reasons: Mutex<Vec<Reason>>,
    /// What the queue refused since it last took a piece.
    gaps: Mutex<Vec<Gap>>,
}

impl Drop for Recording {
    fn drop(&mut self) {
        self.tell_gaps();
        self.queue.send(Job::Close {
            capture: self.capture,
            at_ms: self.elapsed_ms(),
            reasons: std::mem::take(self.reasons.get_mut().unwrap()),
        });
    }
}

impl Recording {
    fn elapsed_ms(&self) -> u64 {
        self.started_at.elapsed().as_millis() as u64
    }

    fn tell_gaps(&self) {
        let gaps = std::mem::take(&mut *self.gaps.lock().unwrap());
        for gap in gaps {
            self.queue.send(Job::Gap {
                capture: self.capture,
                at_ms: self.elapsed_ms(),
                gap,
            });
        }
    }

    fn miss(&self, lane: Lane, call: Call, bytes: usize) {
        let mut gaps = self.gaps.lock().unwrap();
        let known = gaps
            .iter_mut()
            .find(|gap| gap.lane == lane && gap.call == call);
        match known {
            Some(gap) => {
                gap.segments += 1;
                gap.bytes += bytes as u64;
            }
            None => gaps.push(Gap {
                lane,
                call,
                segments: 1,
                bytes: bytes as u64,
            }),
        }
    }

    fn push(&self, lane: Lane, call: Call, bytes: usize, event: impl FnOnce() -> Event) {
        let Some(room) = self.queue.reserve(bytes) else {
            return self.miss(lane, call, bytes);
        };
        // In front of the piece, which is where the missing ones belong.
        self.tell_gaps();
        self.queue.send(Job::Piece {
            capture: self.capture,
            at_ms: self.elapsed_ms(),
            event: event(),
            room,
        });
    }

    /// The body with everything that its markers stand for, and its size in the queue. A text that
    /// can never fit is left out alone, so that a video does not cost the rest of the capture.
    fn json_body(&self, value: Value) -> (Body, usize) {
        let largest = self.max_bytes.min(Queue::limit() / 2) as u64;
        let texts = payload::current().map_or_else(Vec::new, |payload| payload.referenced(&value));
        let mut bytes = crate::upstream::serialized_json_len(&value);
        let blobs = texts.into_iter().map(|(id, text)| {
            let size = text.len();
            let source = (size <= largest).then_some(text);
            if source.is_some() {
                bytes = bytes.saturating_add(size as usize);
            }
            Blob {
                id,
                bytes: size,
                source,
            }
        });
        let blobs = blobs.collect();
        (Body::Json { value, blobs }, bytes)
    }
}

impl Recorder {
    pub(super) fn new(capture: u64, queue: Queue, max_bytes: usize) -> Self {
        let recorder = Self(Arc::new(Recording {
            capture,
            queue,
            started_at: Instant::now(),
            max_bytes,
            calls: AtomicU32::new(0),
            attempts: AtomicU32::new(0),
            reasons: Mutex::default(),
            gaps: Mutex::default(),
        }));
        // Fails without a watcher, and then the caller records the answer itself.
        let _ = STARTED.try_with(|started| started.set(recorder.clone()));
        recorder
    }

    /// Records the answer while the client takes it.
    pub(crate) fn answer(self, response: axum::response::Response) -> axum::response::Response {
        if !response.status().is_success() {
            self.note(Reason::Error);
        }
        self.client_status(response.status(), response.headers());
        response.map(|body| {
            axum::body::Body::new(Answer {
                body,
                recorder: self,
            })
        })
    }

    /// The answer of a request that failed on a socket, where no HTTP response exists.
    pub(crate) fn refused(&self, error: &crate::error::AppError) {
        self.note(Reason::Error);
        self.client_status(error.status, &HeaderMap::new());
        self.client_data(&error.message.clone().into());
    }

    /// Without any tokens the usage is as good as missing.
    pub(crate) fn note_usage(&self, usage: Option<&crate::urp::Usage>) {
        let is_known = usage.is_some_and(|usage| {
            let counts = usage.total();
            counts.input > Some(0) || counts.output > Some(0)
        });
        if !is_known {
            self.note(Reason::NoUsage);
        }
    }

    pub(crate) fn client_request(&self, sent: &HeaderMap, body: Value) {
        let (body, bytes) = self.0.json_body(body);
        self.0
            .push(Lane::ClientRequest, None, bytes, || Event::ClientRequest {
                headers: headers::shown(sent),
                body,
            });
    }

    /// Starts the next try on a channel.
    pub(crate) fn attempt(&self, info: super::AttemptInfo) -> AttemptRecorder {
        let number = self.0.attempts.fetch_add(1, Relaxed) + 1;
        if number > 1 {
            self.note(Reason::Retried);
        }
        self.0.push(Lane::UpstreamRequest, None, 0, || {
            Event::Attempt(Box::new(super::AttemptInfo { number, ..info }))
        });
        AttemptRecorder {
            recorder: self.clone(),
            number,
        }
    }

    pub(crate) fn client_status(&self, status: StatusCode, sent: &HeaderMap) {
        self.0
            .push(Lane::ClientResponse, None, 0, || Event::Status {
                call: None,
                status: status.as_u16(),
                headers: headers::shown(sent),
            });
    }

    pub(crate) fn client_data(&self, bytes: &Bytes) {
        self.0
            .push(Lane::ClientResponse, None, bytes.len(), || Event::Data {
                call: None,
                bytes: bytes.clone(),
            });
    }

    pub(crate) fn client_file(&self, spool: &Arc<Spool>) {
        self.0
            .push(Lane::ClientResponse, None, spool.len() as usize, || {
                Event::File {
                    spool: spool.clone(),
                }
            });
    }

    /// Marks the capture as abnormal.
    pub(crate) fn note(&self, reason: Reason) {
        let mut reasons = self.0.reasons.lock().unwrap();
        if !reasons.contains(&reason) {
            reasons.push(reason);
        }
    }
}

/// One try on one channel. It can send more than once: again in full after the upstream forgot the
/// earlier turn, or in parallel when the input was split.
#[derive(Clone)]
pub(crate) struct AttemptRecorder {
    recorder: Recorder,
    number: u32,
}

impl AttemptRecorder {
    pub(crate) fn call_text(&self, via: &'static str, body: Bytes) -> CallRecorder {
        let bytes = body.len();
        self.call(via, Body::Text(body), bytes)
    }

    pub(crate) fn call_json(&self, via: &'static str, body: Value) -> CallRecorder {
        let (body, bytes) = self.recorder.0.json_body(body);
        self.call(via, body, bytes)
    }

    fn call(&self, via: &'static str, body: Body, bytes: usize) -> CallRecorder {
        let recording = &self.recorder.0;
        let call = recording.calls.fetch_add(1, Relaxed) + 1;
        recording.push(Lane::UpstreamRequest, Some(call), bytes, || Event::Call {
            attempt: self.number,
            call,
            via,
            body,
        });
        CallRecorder {
            recorder: self.recorder.clone(),
            call,
        }
    }

    /// Another attempt can still answer, so an error here does not make the request a failure.
    pub(crate) fn end(&self, error: Option<Value>) {
        self.recorder
            .0
            .push(Lane::UpstreamResponse, None, 0, || Event::AttemptEnd {
                attempt: self.number,
                error,
            });
    }
}

/// One send to an upstream and everything that comes back for it.
#[derive(Clone)]
pub(crate) struct CallRecorder {
    recorder: Recorder,
    call: u32,
}

impl CallRecorder {
    pub(crate) fn head(&self, path: &str, sent: &HeaderMap) {
        self.recorder
            .0
            .push(Lane::UpstreamRequest, Some(self.call), 0, || {
                Event::CallHead {
                    call: self.call,
                    path: path.to_owned(),
                    headers: headers::shown(sent),
                }
            });
    }

    pub(crate) fn status(&self, status: StatusCode, received: &HeaderMap) {
        self.recorder
            .0
            .push(Lane::UpstreamResponse, Some(self.call), 0, || {
                Event::Status {
                    call: Some(self.call),
                    status: status.as_u16(),
                    headers: headers::shown(received),
                }
            });
    }

    pub(crate) fn data(&self, bytes: &Bytes) {
        let lane = Lane::UpstreamResponse;
        self.recorder
            .0
            .push(lane, Some(self.call), bytes.len(), || Event::Data {
                call: Some(self.call),
                bytes: bytes.clone(),
            });
    }

    pub(crate) fn message_text(&self, text: &str) {
        let lane = Lane::UpstreamResponse;
        self.recorder
            .0
            .push(lane, Some(self.call), text.len(), || Event::Message {
                call: self.call,
                body: Body::Text(Bytes::copy_from_slice(text.as_bytes())),
            });
    }

    pub(crate) fn message_json(&self, value: &Value) {
        let (body, bytes) = self.recorder.0.json_body(value.clone());
        let lane = Lane::UpstreamResponse;
        self.recorder
            .0
            .push(lane, Some(self.call), bytes, || Event::Message {
                call: self.call,
                body,
            });
    }
}

/// The latest send of an attempt on a socket. The messages that follow belong to it.
#[derive(Clone, Default)]
pub(crate) struct CallSlot(Arc<Mutex<Option<CallRecorder>>>);

impl CallSlot {
    pub(crate) fn set(&self, call: Option<CallRecorder>) {
        *self.0.lock().unwrap() = call;
    }

    pub(crate) fn get(&self) -> Option<CallRecorder> {
        self.0.lock().unwrap().clone()
    }
}

tokio::task_local! {
    static ATTEMPT: AttemptRecorder;
    /// Where a handler leaves its recorder for whoever sends the answer.
    static STARTED: Arc<OnceLock<Recorder>>;
}

/// Runs a handler and returns the recorder of the capture that it started.
pub(crate) async fn watching<T>(work: impl Future<Output = T>) -> (T, Option<Recorder>) {
    let started = Arc::<OnceLock<Recorder>>::default();
    let output = STARTED.scope(started.clone(), work).await;
    (output, started.get().cloned())
}

/// The answer on its way to the client. It is recorded as the connection takes it, so a client that
/// left early shows as one.
struct Answer {
    body: axum::body::Body,
    recorder: Recorder,
}

impl http_body::Body for Answer {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<Bytes>, axum::Error>>> {
        let polled = Pin::new(&mut self.body).poll_frame(cx);
        if let Poll::Ready(Some(Ok(frame))) = &polled
            && let Some(bytes) = frame.data_ref()
        {
            self.recorder.client_data(bytes);
        }
        polled
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    // Keeps the `Content-Length` that the answer has without a capture.
    fn size_hint(&self) -> http_body::SizeHint {
        self.body.size_hint()
    }
}

/// Lets the HTTP client below `work` record what it sends for this attempt.
pub(crate) async fn during<T>(
    attempt: Option<AttemptRecorder>,
    work: impl Future<Output = T>,
) -> T {
    match attempt {
        Some(attempt) => ATTEMPT.scope(attempt, work).await,
        None => work.await,
    }
}

pub(crate) fn current_attempt() -> Option<AttemptRecorder> {
    ATTEMPT.try_with(Clone::clone).ok()
}

/// The body of an upstream. When its request is recorded, so is every chunk, as it came and before
/// anything reads it.
pub(crate) fn body_of(
    mut response: reqwest::Response,
) -> impl Stream<Item = reqwest::Result<Bytes>> + Send {
    let call = response.extensions_mut().remove::<CallRecorder>();
    response.bytes_stream().inspect_ok(move |bytes| {
        if let Some(call) = &call {
            call.data(bytes);
        }
    })
}
