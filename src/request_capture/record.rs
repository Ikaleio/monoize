//! A capture as the request path sees it. Nothing in here waits: a piece goes into the queue of the
//! writer, or it is counted as missing.

use super::headers;
use super::queue::{Blob, Body, Call, Event, Gap, Job, Lane, Queue};
use axum::http::{HeaderMap, StatusCode};
use bytes::Bytes;
use monoize_core::payload::{self, Spool};
use serde_json::Value;
use std::pin::Pin;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Instant;

use monoize_core::capture::{AttemptInfo, AttemptRecorder, Reason, Recorder, Recording};

pub(super) struct WireRecording {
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

impl Drop for WireRecording {
    fn drop(&mut self) {
        self.tell_gaps();
        self.queue.send(Job::Close {
            capture: self.capture,
            at_ms: self.elapsed_ms(),
            reasons: std::mem::take(self.reasons.get_mut().unwrap()),
        });
    }
}

impl WireRecording {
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
        let mut bytes = monoize_core::upstream::serialized_json_len(&value);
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

impl WireRecording {
    pub(super) fn start(capture: u64, queue: Queue, max_bytes: usize) -> Recorder {
        let recorder: Recorder = Arc::new(Self {
            capture,
            queue,
            started_at: Instant::now(),
            max_bytes,
            calls: AtomicU32::new(0),
            attempts: AtomicU32::new(0),
            reasons: Mutex::default(),
            gaps: Mutex::default(),
        });
        monoize_core::capture::started(&recorder);
        recorder
    }

    fn call(&self, number: u32, via: &'static str, body: Body, bytes: usize) -> u32 {
        let call = self.calls.fetch_add(1, Relaxed) + 1;
        self.push(Lane::UpstreamRequest, Some(call), bytes, || Event::Call {
            attempt: number,
            call,
            via,
            body,
        });
        call
    }
}

impl Recording for WireRecording {
    /// Records the answer while the client takes it.
    fn answer(self: Arc<Self>, response: axum::response::Response) -> axum::response::Response {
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
    fn refused(&self, error: &monoize_core::error::AppError) {
        self.note(Reason::Error);
        self.client_status(error.status, &HeaderMap::new());
        self.client_data(&error.message.clone().into());
    }

    /// Without any tokens the usage is as good as missing.
    fn note_usage(&self, usage: Option<&monoize_core::urp::Usage>) {
        let is_known = usage.is_some_and(|usage| {
            let counts = usage.total();
            counts.input > Some(0) || counts.output > Some(0)
        });
        if !is_known {
            self.note(Reason::NoUsage);
        }
    }

    fn client_request(&self, sent: &HeaderMap, body: Value) {
        let (body, bytes) = self.json_body(body);
        self.push(Lane::ClientRequest, None, bytes, || Event::ClientRequest {
            headers: headers::shown(sent),
            body,
        });
    }

    /// Starts the next try on a channel.
    fn attempt(self: Arc<Self>, info: AttemptInfo) -> AttemptRecorder {
        let number = self.attempts.fetch_add(1, Relaxed) + 1;
        if number > 1 {
            self.note(Reason::Retried);
        }
        self.push(Lane::UpstreamRequest, None, 0, || {
            Event::Attempt(Box::new(AttemptInfo { number, ..info }))
        });
        AttemptRecorder {
            recorder: self,
            number,
        }
    }

    fn client_status(&self, status: StatusCode, sent: &HeaderMap) {
        self.push(Lane::ClientResponse, None, 0, || Event::Status {
            call: None,
            status: status.as_u16(),
            headers: headers::shown(sent),
        });
    }

    fn client_data(&self, bytes: &Bytes) {
        self.push(Lane::ClientResponse, None, bytes.len(), || Event::Data {
            call: None,
            bytes: bytes.clone(),
        });
    }

    fn client_file(&self, spool: &Arc<Spool>) {
        self.push(Lane::ClientResponse, None, spool.len() as usize, || {
            Event::File {
                spool: spool.clone(),
            }
        });
    }

    /// Marks the capture as abnormal.
    fn note(&self, reason: Reason) {
        let mut reasons = self.reasons.lock().unwrap();
        if !reasons.contains(&reason) {
            reasons.push(reason);
        }
    }

    fn call_text(&self, number: u32, via: &'static str, body: Bytes) -> u32 {
        let bytes = body.len();
        self.call(number, via, Body::Text(body), bytes)
    }

    fn call_json(&self, number: u32, via: &'static str, body: Value) -> u32 {
        let (body, bytes) = self.json_body(body);
        self.call(number, via, body, bytes)
    }

    /// Another attempt can still answer, so an error here does not make the request a failure.
    fn end(&self, number: u32, error: Option<Value>) {
        self.push(Lane::UpstreamResponse, None, 0, || Event::AttemptEnd {
            attempt: number,
            error,
        });
    }
    fn head(&self, call: u32, path: &str, sent: &HeaderMap) {
        self.push(Lane::UpstreamRequest, Some(call), 0, || Event::CallHead {
            call,
            path: path.to_owned(),
            headers: headers::shown(sent),
        });
    }

    fn status(&self, call: u32, status: StatusCode, received: &HeaderMap) {
        self.push(Lane::UpstreamResponse, Some(call), 0, || Event::Status {
            call: Some(call),
            status: status.as_u16(),
            headers: headers::shown(received),
        });
    }

    fn data(&self, call: u32, bytes: &Bytes) {
        let lane = Lane::UpstreamResponse;
        self.push(lane, Some(call), bytes.len(), || Event::Data {
            call: Some(call),
            bytes: bytes.clone(),
        });
    }

    fn message_text(&self, call: u32, text: &str) {
        let lane = Lane::UpstreamResponse;
        self.push(lane, Some(call), text.len(), || Event::Message {
            call,
            body: Body::Text(Bytes::copy_from_slice(text.as_bytes())),
        });
    }

    fn message_json(&self, call: u32, value: &Value) {
        let (body, bytes) = self.json_body(value.clone());
        let lane = Lane::UpstreamResponse;
        self.push(lane, Some(call), bytes, || Event::Message { call, body });
    }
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
