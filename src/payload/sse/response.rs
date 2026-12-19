use super::WireEvent;
use crate::payload::file_stream;
use bytes::{Bytes, BytesMut};
use futures_util::{Stream, StreamExt};
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

/// Max bytes coalesced from already-ready frames in `rx` before returning a
/// single `Bytes` chunk to Hyper (zero added latency; only drains non-blockingly).
const COALESCE_MAX_BYTES: usize = 16 * 1024;
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(15);

struct HeartbeatTimer {
    payload: &'static [u8],
    sleep: Option<Pin<Box<tokio::time::Sleep>>>,
    armed: bool,
}

impl HeartbeatTimer {
    fn new(payload: &'static [u8]) -> Self {
        Self {
            payload,
            sleep: None,
            armed: false,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }

    fn poll(&mut self, cx: &mut Context<'_>) -> Poll<Option<io::Result<Bytes>>> {
        if self.payload.is_empty() {
            return Poll::Pending;
        }
        if !self.armed {
            let deadline = tokio::time::Instant::now() + HEARTBEAT_INTERVAL;
            match &mut self.sleep {
                Some(sleep) => sleep.as_mut().reset(deadline),
                None => self.sleep = Some(Box::pin(tokio::time::sleep_until(deadline))),
            }
            self.armed = true;
        }
        let sleep = self.sleep.as_mut().expect("heartbeat sleep armed");
        if sleep.as_mut().poll(cx).is_ready() {
            self.armed = false;
            return Poll::Ready(Some(Ok(Bytes::from_static(self.payload))));
        }
        Poll::Pending
    }
}

trait WireSource: Unpin {
    fn poll_wire_event(&mut self, cx: &mut Context<'_>) -> Poll<Option<WireEvent>>;
}

struct SseWireStream<S> {
    source: S,
    heartbeat: HeartbeatTimer,
    file: Option<futures_util::stream::BoxStream<'static, io::Result<Bytes>>>,
}

impl<S: WireSource> SseWireStream<S> {
    fn new(source: S, heartbeat: &'static [u8]) -> Self {
        Self {
            source,
            heartbeat: HeartbeatTimer::new(heartbeat),
            file: None,
        }
    }
}

impl<S: WireSource> Stream for SseWireStream<S> {
    type Item = io::Result<Bytes>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        loop {
            if let Some(stream) = &mut this.file {
                match stream.as_mut().poll_next(cx) {
                    Poll::Ready(Some(chunk)) => return Poll::Ready(Some(chunk)),
                    Poll::Ready(None) => this.file = None,
                    Poll::Pending => return Poll::Pending,
                }
            }
            match this.source.poll_wire_event(cx) {
                Poll::Ready(Some(WireEvent::Bytes(bytes))) => {
                    this.heartbeat.disarm();
                    return Poll::Ready(Some(Ok(bytes)));
                }
                Poll::Ready(Some(WireEvent::File(spool))) => {
                    this.heartbeat.disarm();
                    let len = spool.len();
                    match file_stream(spool, 0..len) {
                        Ok(stream) => {
                            this.file = Some(stream.boxed());
                            continue;
                        }
                        Err(err) => return Poll::Ready(Some(Err(err))),
                    }
                }
                Poll::Ready(Some(WireEvent::Abort)) => return Poll::Ready(Some(Err(aborted()))),
                Poll::Ready(None) => return Poll::Ready(None),
                Poll::Pending => return this.heartbeat.poll(cx),
            }
        }
    }
}

fn aborted() -> io::Error {
    io::Error::new(
        io::ErrorKind::ConnectionAborted,
        "upstream stream interrupted",
    )
}

struct ChannelSource<L, F> {
    rx: tokio::sync::mpsc::Receiver<WireEvent>,
    /// A queued file or abort that ended a coalesced run of bytes.
    pending: Option<WireEvent>,
    _lifetime: L,
    on_first_event: Option<F>,
}

impl<L, F> ChannelSource<L, F> {
    fn coalesce_bytes(&mut self, first: Bytes) -> Bytes {
        if first.len() >= COALESCE_MAX_BYTES {
            return first;
        }
        let mut combined: Option<BytesMut> = None;
        loop {
            match self.rx.try_recv() {
                Ok(WireEvent::Bytes(next)) => {
                    let buf = combined.get_or_insert_with(|| {
                        let mut b = BytesMut::with_capacity(
                            (first.len() + next.len() + 256).min(COALESCE_MAX_BYTES),
                        );
                        b.extend_from_slice(&first);
                        b
                    });
                    buf.extend_from_slice(&next);
                    if buf.len() >= COALESCE_MAX_BYTES {
                        break;
                    }
                }
                Ok(event @ (WireEvent::File(_) | WireEvent::Abort)) => {
                    self.pending = Some(event);
                    break;
                }
                Err(_) => break,
            }
        }
        match combined {
            Some(buf) => buf.freeze(),
            None => first,
        }
    }
}

impl<L: Unpin, F: FnOnce() + Unpin> WireSource for ChannelSource<L, F> {
    fn poll_wire_event(&mut self, cx: &mut Context<'_>) -> Poll<Option<WireEvent>> {
        if let Some(event) = self.pending.take() {
            return Poll::Ready(Some(event));
        }
        match self.rx.poll_recv(cx) {
            Poll::Ready(Some(event)) => {
                if let Some(cb) = self.on_first_event.take() {
                    cb();
                }
                match event {
                    WireEvent::Bytes(first) => {
                        Poll::Ready(Some(WireEvent::Bytes(self.coalesce_bytes(first))))
                    }
                    event @ (WireEvent::File(_) | WireEvent::Abort) => Poll::Ready(Some(event)),
                }
            }
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
    }
}

struct GenericSource(
    futures_util::stream::BoxStream<'static, Result<WireEvent, std::convert::Infallible>>,
);

impl WireSource for GenericSource {
    fn poll_wire_event(&mut self, cx: &mut Context<'_>) -> Poll<Option<WireEvent>> {
        match self.0.as_mut().poll_next(cx) {
            Poll::Ready(Some(Ok(event))) => Poll::Ready(Some(event)),
            Poll::Ready(Some(Err(never))) => match never {},
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
    }
}

fn sse_response_headers() -> [(axum::http::header::HeaderName, &'static str); 3] {
    [
        (axum::http::header::CONTENT_TYPE, "text/event-stream"),
        (axum::http::header::CACHE_CONTROL, "no-cache, no-transform"),
        (
            axum::http::header::HeaderName::from_static("x-accel-buffering"),
            "no",
        ),
    ]
}

/// Zero-indirection SSE response backed directly by `mpsc::Receiver<WireEvent>`,
/// with lazy heartbeat timer and non-blocking coalescing of already-queued frames.
pub(crate) fn channel_response<L, F>(
    rx: tokio::sync::mpsc::Receiver<WireEvent>,
    heartbeat: &'static [u8],
    lifetime: L,
    on_first_event: F,
) -> axum::response::Response
where
    L: Send + Unpin + 'static,
    F: FnOnce() + Send + Unpin + 'static,
{
    use axum::response::IntoResponse;
    let source = ChannelSource {
        rx,
        pending: None,
        _lifetime: lifetime,
        on_first_event: Some(on_first_event),
    };
    let stream = SseWireStream::new(source, heartbeat);
    (
        sse_response_headers(),
        axum::body::Body::from_stream(stream),
    )
        .into_response()
}

pub(crate) fn response<S>(events: S, heartbeat: &'static [u8]) -> axum::response::Response
where
    S: futures_util::Stream<Item = Result<WireEvent, std::convert::Infallible>> + Send + 'static,
{
    use axum::response::IntoResponse;
    let stream = SseWireStream::new(GenericSource(events.boxed()), heartbeat);
    (
        sse_response_headers(),
        axum::body::Body::from_stream(stream),
    )
        .into_response()
}

/// Gemini frames always contain one unnamed JSON data line. Strip its transport
/// delimiters without reserializing or reading a spooled payload into memory.
pub(crate) fn json_array_response<S>(events: S) -> axum::response::Response
where
    S: futures_util::Stream<Item = Result<WireEvent, std::convert::Infallible>> + Send + 'static,
{
    use axum::response::IntoResponse;

    type FileChunks = futures_util::stream::BoxStream<'static, io::Result<Bytes>>;
    let chunks = futures_util::stream::try_unfold(
        (events.boxed(), None::<WireEvent>, None::<FileChunks>, false),
        |(mut events, mut pending, mut file, mut started)| async move {
            const PREFIX: usize = b"data: ".len();
            const SUFFIX: usize = b"\n\n".len();
            loop {
                if let Some(chunks) = &mut file {
                    if let Some(chunk) = chunks.next().await {
                        return Ok(Some((chunk?, (events, pending, file, started))));
                    }
                    file = None;
                }
                let frame = match pending.take() {
                    Some(frame) => frame,
                    None => match events.next().await {
                        Some(Ok(frame)) if started => {
                            return Ok(Some((
                                Bytes::from_static(b","),
                                (events, Some(frame), file, started),
                            )));
                        }
                        Some(Ok(frame)) => frame,
                        Some(Err(never)) => match never {},
                        None => return Ok::<_, io::Error>(None),
                    },
                };
                started = true;
                match frame {
                    WireEvent::Bytes(bytes) => {
                        let data = bytes.slice(PREFIX..bytes.len() - SUFFIX);
                        return Ok(Some((data, (events, pending, file, started))));
                    }
                    WireEvent::File(spool) => {
                        let end = spool.len() - SUFFIX as u64;
                        file = Some(file_stream(spool, PREFIX as u64..end)?.boxed());
                    }
                    WireEvent::Abort => return Err(aborted()),
                }
            }
        },
    );
    let body = futures_util::stream::once(async { Ok::<_, io::Error>(Bytes::from_static(b"[")) })
        .chain(chunks)
        .chain(futures_util::stream::once(async {
            Ok(Bytes::from_static(b"]"))
        }));
    (
        [
            (axum::http::header::CONTENT_TYPE, "application/json"),
            (axum::http::header::CACHE_CONTROL, "no-cache, no-transform"),
            (
                axum::http::header::HeaderName::from_static("x-accel-buffering"),
                "no",
            ),
        ],
        axum::body::Body::from_stream(body),
    )
        .into_response()
}
