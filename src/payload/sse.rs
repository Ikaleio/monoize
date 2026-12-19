use super::{CHUNK, JsonInput, Payload, ReadError, SpoolWriter, WIRE_LIMIT, write_json};
use bytes::{Bytes, BytesMut};
use serde_json::Value;
use std::io::{self, Write};
use std::pin::Pin;
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

mod response;

pub(crate) use response::{channel_response, json_array_response, response};

pub(crate) struct Frame {
    pub(crate) event: String,
    pub(crate) data: FrameData,
}

pub(crate) enum FrameData {
    Text(String),
    /// Single-line UTF-8 validated SSE data sliced zero-copy from the incoming HTTP chunk.
    Bytes(Bytes),
    Json(Result<Value, ReadError>),
}

impl FrameData {
    #[inline]
    pub(crate) fn as_bytes_slice(&self) -> Option<&[u8]> {
        match self {
            Self::Text(text) => Some(text.as_bytes()),
            Self::Bytes(bytes) => Some(bytes.as_ref()),
            Self::Json(_) => None,
        }
    }

    #[inline]
    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text.as_str()),
            Self::Bytes(bytes) => std::str::from_utf8(bytes).ok(),
            Self::Json(_) => None,
        }
    }

    pub(crate) fn into_text(self) -> Option<String> {
        match self {
            Self::Text(text) => Some(text),
            Self::Bytes(bytes) => String::from_utf8(bytes.to_vec()).ok(),
            Self::Json(_) => None,
        }
    }

    #[inline]
    pub(crate) fn is_done(&self) -> bool {
        match self {
            Self::Text(text) => text.trim() == "[DONE]",
            Self::Bytes(bytes) => bytes.trim_ascii() == b"[DONE]",
            Self::Json(_) => false,
        }
    }

    pub(crate) fn into_json(self) -> Result<Value, (String, String)> {
        match self {
            Self::Text(text) => {
                serde_json::from_str(&text).map_err(|error| (error.to_string(), text))
            }
            Self::Bytes(bytes) => serde_json::from_slice(&bytes).map_err(|error| {
                (
                    error.to_string(),
                    String::from_utf8_lossy(&bytes).into_owned(),
                )
            }),
            Self::Json(result) => result.map_err(|error| (error.to_string(), String::new())),
        }
    }
}

impl From<String> for FrameData {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum SseError {
    #[error("upstream stream idle for {0}ms without data")]
    Idle(u64),
    #[error("{0}")]
    Decode(String),
    /// The upstream body broke off: a reset, an unexpected EOF, or a truncated chunk.
    #[error("{0}")]
    Interrupted(String),
}

/// The code of an upstream stream whose transport broke off mid-response.
pub(crate) const UPSTREAM_STREAM_INTERRUPTED: &str = "upstream_stream_interrupted";

impl SseError {
    pub(crate) fn into_app(self) -> crate::error::AppError {
        let (status, code) = match self {
            Self::Idle(_) => (
                axum::http::StatusCode::GATEWAY_TIMEOUT,
                "upstream_idle_timeout",
            ),
            Self::Decode(_) => (
                axum::http::StatusCode::BAD_GATEWAY,
                "upstream_stream_decode_failed",
            ),
            Self::Interrupted(_) => (
                axum::http::StatusCode::BAD_GATEWAY,
                UPSTREAM_STREAM_INTERRUPTED,
            ),
        };
        crate::error::AppError::new(status, code, self.to_string())
    }
}

pub(crate) struct Frames {
    chunks:
        std::pin::Pin<Box<dyn futures_util::Stream<Item = Result<Bytes, reqwest::Error>> + Send>>,
    payload: Arc<Payload>,
    chunk: Bytes,
    chunk_pos: usize,
    chunk_utf8_complete: bool,
    idle_ms: u64,
    idle_sleep: Option<Pin<Box<tokio::time::Sleep>>>,
    bytes: usize,
    skip_lf: bool,
    utf8_tail: Vec<u8>,
    line: Line,
    name: String,
    data: Data,
    scratch_buf: Vec<u8>,
    has_data: bool,
    text_only: bool,
    first: bool,
}

enum Line {
    Start { buf: [u8; 8], len: u8 },
    Data { skip_space: bool },
    Event(Vec<u8>),
    Ignore,
}

impl Line {
    fn start() -> Self {
        Self::Start {
            buf: [0; 8],
            len: 0,
        }
    }
}

#[derive(Default)]
enum Data {
    #[default]
    Empty,
    Slice(Bytes),
    Text(Vec<u8>),
    Json(Result<Box<JsonInput>, ReadError>),
    Spool(Box<SpoolWriter>),
}

impl Frames {
    pub(crate) fn new(response: reqwest::Response, idle_ms: u64, text_only: bool) -> Self {
        Self {
            chunks: Box::pin(response.bytes_stream()),
            payload: super::current().unwrap_or_default(),
            chunk: Bytes::new(),
            chunk_pos: 0,
            chunk_utf8_complete: false,
            idle_ms,
            idle_sleep: None,
            bytes: 0,
            skip_lf: false,
            utf8_tail: Vec::new(),
            line: Line::start(),
            name: String::new(),
            data: Data::Empty,
            scratch_buf: Vec::new(),
            has_data: false,
            text_only,
            first: true,
        }
    }

    async fn next_chunk(&mut self) -> Result<Option<Bytes>, SseError> {
        let idle_ms = self.idle_ms;
        let timeout = Duration::from_millis(idle_ms.max(1));
        let mut armed = false;
        std::future::poll_fn(|cx| {
            if let Poll::Ready(item) = self.chunks.as_mut().poll_next(cx) {
                return Poll::Ready(match item {
                    None => Ok(None),
                    Some(Err(error)) => {
                        Err(SseError::Interrupted(crate::error::error_chain(&error)))
                    }
                    Some(Ok(chunk)) => Ok(Some(chunk)),
                });
            }
            if !armed {
                let deadline = tokio::time::Instant::now() + timeout;
                match &mut self.idle_sleep {
                    Some(sleep) => sleep.as_mut().reset(deadline),
                    None => self.idle_sleep = Some(Box::pin(tokio::time::sleep_until(deadline))),
                }
                armed = true;
            }
            if self
                .idle_sleep
                .as_mut()
                .expect("idle sleep armed")
                .as_mut()
                .poll(cx)
                .is_ready()
            {
                return Poll::Ready(Err(SseError::Idle(idle_ms)));
            }
            Poll::Pending
        })
        .await
    }

    pub(crate) async fn next(&mut self) -> Result<Option<Frame>, SseError> {
        loop {
            if self.chunk_pos >= self.chunk.len() {
                let Some(next) = self.next_chunk().await? else {
                    if !self.utf8_tail.is_empty() {
                        return Err(SseError::Decode("incomplete UTF-8 in upstream SSE".into()));
                    }
                    return Ok(None);
                };
                let tail_was_empty = self.utf8_tail.is_empty();
                check_utf8(&mut self.utf8_tail, &next)?;
                self.chunk_utf8_complete = tail_was_empty && self.utf8_tail.is_empty();
                self.chunk = next;
                self.chunk_pos = 0;
                if self.chunk.is_empty() {
                    continue;
                }
            }
            if std::mem::take(&mut self.skip_lf) && self.chunk[self.chunk_pos] == b'\n' {
                self.chunk_pos += 1;
                if self.bytes != 0 {
                    self.bytes = self.bytes.saturating_add(1);
                }
                if self.chunk_pos >= self.chunk.len() {
                    continue;
                }
            }
            let remaining = &self.chunk[self.chunk_pos..];
            let end = memchr::memchr2(b'\r', b'\n', remaining).unwrap_or(remaining.len());
            let finished = end < remaining.len();
            let line_start = self.chunk_pos;
            let line_end = line_start + end;
            self.bytes = self.bytes.saturating_add(end + usize::from(finished));
            if self.bytes > WIRE_LIMIT {
                return Err(SseError::Decode(format!(
                    "upstream SSE event exceeds {WIRE_LIMIT} bytes"
                )));
            }
            // Fast path: blank terminator line (common case right after `data: ...`).
            if finished && end == 0 {
                self.skip_lf = self.chunk[line_end] == b'\r';
                self.chunk_pos = line_end + 1;
                if let Some(frame) = self.end_line()? {
                    return Ok(Some(frame));
                }
                continue;
            }
            // Fast path: single-line `data: ...` fully inside `self.chunk` when no prior data exists.
            if finished
                && !self.has_data
                && !self.first
                && self.chunk_utf8_complete
                && end <= CHUNK + 6
                && matches!(self.line, Line::Start { len: 0, .. })
                && let Some(rest) = self.chunk[line_start..line_end].strip_prefix(b"data:")
            {
                let skip = usize::from(rest.first() == Some(&b' '));
                let data_start = line_start + 5 + skip;
                self.has_data = true;
                self.data = Data::Slice(self.chunk.slice(data_start..line_end));
                self.skip_lf = self.chunk[line_end] == b'\r';
                self.chunk_pos = line_end + 1;
                self.line = Line::start();
                continue;
            }
            let chunk = self.chunk.clone();
            self.chunk_pos = if finished {
                self.skip_lf = chunk[line_end] == b'\r';
                line_end + 1
            } else {
                line_end
            };
            self.feed_line(&chunk[line_start..line_end])?;
            if finished && let Some(frame) = self.end_line()? {
                return Ok(Some(frame));
            }
        }
    }

    fn feed_line(&mut self, bytes: &[u8]) -> Result<(), SseError> {
        match &mut self.line {
            Line::Start { buf, len } => {
                if bytes.is_empty() {
                    return Ok(());
                }
                let end = memchr::memchr(b':', bytes).unwrap_or(bytes.len());
                let max_prefix = if self.first { 8 } else { 5 };
                let cur = usize::from(*len);
                if cur + end > max_prefix {
                    self.line = Line::Ignore;
                    return Ok(());
                }
                buf[cur..cur + end].copy_from_slice(&bytes[..end]);
                *len = (cur + end) as u8;
                if end < bytes.len() {
                    let prefix = &buf[..usize::from(*len)];
                    let prefix = prefix
                        .strip_prefix(b"\xef\xbb\xbf")
                        .filter(|_| self.first)
                        .unwrap_or(prefix);
                    self.line = match prefix {
                        b"data" => {
                            self.start_data()?;
                            Line::Data { skip_space: true }
                        }
                        b"event" => Line::Event(Vec::new()),
                        _ => Line::Ignore,
                    };
                    self.feed_line(&bytes[end + 1..])?;
                }
            }
            Line::Data { skip_space } => {
                if !bytes.is_empty() {
                    let skip = std::mem::take(skip_space) && bytes[0] == b' ';
                    self.push_data(&bytes[usize::from(skip)..])?;
                }
            }
            Line::Event(name) => {
                if name.len() + bytes.len() > CHUNK {
                    return Err(SseError::Decode(
                        "upstream SSE event name is too long".into(),
                    ));
                }
                name.extend_from_slice(bytes);
            }
            Line::Ignore => {}
        }
        Ok(())
    }

    fn start_data(&mut self) -> Result<(), SseError> {
        if std::mem::replace(&mut self.has_data, true) {
            self.push_data(b"\n")?;
        } else {
            let mut buf = std::mem::take(&mut self.scratch_buf);
            buf.clear();
            self.data = Data::Text(buf);
        }
        Ok(())
    }

    fn push_data(&mut self, bytes: &[u8]) -> Result<(), SseError> {
        let spool_error = |error: io::Error| SseError::Decode(format!("payload spool: {error}"));
        if let Data::Slice(slice) = &self.data {
            let mut buf = std::mem::take(&mut self.scratch_buf);
            buf.clear();
            buf.extend_from_slice(slice);
            self.data = Data::Text(buf);
        }
        match &mut self.data {
            Data::Text(text) if text.len() + bytes.len() <= CHUNK => text.extend_from_slice(bytes),
            Data::Text(text) if self.text_only => {
                let mut spool = SpoolWriter::new().map_err(spool_error)?;
                spool
                    .write_all(text)
                    .and_then(|()| spool.write_all(bytes))
                    .map_err(spool_error)?;
                self.data = Data::Spool(Box::new(spool));
            }
            Data::Text(text) => {
                let mut input = JsonInput::new(self.payload.clone());
                let result = input.push(text).and_then(|()| input.push(bytes));
                if let Err(ReadError::Spool(error)) = result {
                    return Err(spool_error(error));
                }
                self.data = Data::Json(result.map(|()| Box::new(input)));
            }
            Data::Json(result) => {
                if let Ok(input) = result
                    && let Err(error) = input.push(bytes)
                {
                    if let ReadError::Spool(error) = error {
                        return Err(spool_error(error));
                    }
                    *result = Err(error);
                }
            }
            Data::Spool(spool) => spool.write_all(bytes).map_err(spool_error)?,
            Data::Slice(_) | Data::Empty => {
                unreachable!("an SSE data line initializes the accumulator")
            }
        }
        Ok(())
    }

    fn end_line(&mut self) -> Result<Option<Frame>, SseError> {
        let first = std::mem::take(&mut self.first);
        match std::mem::replace(&mut self.line, Line::start()) {
            Line::Start { buf, len }
                if len == 0 || (first && &buf[..usize::from(len)] == b"\xef\xbb\xbf") =>
            {
                self.bytes = 0;
                let mut event = std::mem::take(&mut self.name);
                if event.is_empty() {
                    event = "message".to_owned();
                }
                if !std::mem::take(&mut self.has_data) {
                    return Ok(None);
                }
                let data = match std::mem::take(&mut self.data) {
                    Data::Slice(bytes) => FrameData::Bytes(bytes),
                    Data::Text(bytes) => {
                        let text = String::from_utf8(bytes)
                            .map_err(|error| SseError::Decode(error.to_string()))?;
                        FrameData::Text(text)
                    }
                    Data::Json(input) => FrameData::Json(input.and_then(|input| input.finish())),
                    Data::Spool(spool) => FrameData::Text(
                        self.payload.insert(
                            spool
                                .finish()
                                .map_err(|error| SseError::Decode(error.to_string()))?,
                        ),
                    ),
                    Data::Empty => unreachable!("an SSE event with data has an accumulator"),
                };
                return Ok(Some(Frame { event, data }));
            }
            Line::Start { buf, len } if &buf[..usize::from(len)] == b"data" => self.start_data()?,
            Line::Start { buf, len } if &buf[..usize::from(len)] == b"event" => self.name.clear(),
            Line::Event(name) => {
                let name = name.strip_prefix(b" ").unwrap_or(&name);
                self.name = std::str::from_utf8(name)
                    .map_err(|error| SseError::Decode(error.to_string()))?
                    .to_owned();
            }
            _ => {}
        }
        Ok(None)
    }
}

fn check_utf8(tail: &mut Vec<u8>, mut bytes: &[u8]) -> Result<(), SseError> {
    let invalid = |error: std::str::Utf8Error| SseError::Decode(error.to_string());
    while !tail.is_empty() {
        let Some((&byte, rest)) = bytes.split_first() else {
            return Ok(());
        };
        bytes = rest;
        tail.push(byte);
        match std::str::from_utf8(tail) {
            Ok(_) => tail.clear(),
            Err(error) if error.error_len().is_none() => {}
            Err(error) => return Err(invalid(error)),
        }
    }
    if let Err(error) = std::str::from_utf8(bytes) {
        if error.error_len().is_some() {
            return Err(invalid(error));
        }
        tail.extend_from_slice(&bytes[error.valid_up_to()..]);
    }
    Ok(())
}

pub(crate) const HEARTBEAT: &[u8] = b": heartbeat\n\n";
pub(crate) const PING: &[u8] = b"event: ping\ndata: {\"type\":\"ping\"}\n\n";

/// Writes `text` as a JSON string literal (including quotes) into `buf`.
#[inline]
pub(crate) fn push_json_str(buf: &mut Vec<u8>, text: &str) {
    let _ = serde_json::to_writer(buf, text);
}

/// Writes `text` as a JSON string literal (including quotes) into a `BytesMut` slab.
#[inline]
pub(crate) fn push_json_str_bytes(buf: &mut BytesMut, text: &str) {
    use bytes::BufMut as _;
    let _ = serde_json::to_writer(buf.writer(), text);
}

/// Sends a pre-formatted SSE frame directly into `tx`, honoring active SSE capture
/// and downstream close detection without touching `serde_json::Value`.
pub(crate) async fn send_wire_bytes(tx: &tokio::sync::mpsc::Sender<WireEvent>, bytes: Bytes) {
    if let Some(capture) = crate::request_capture::current_sse_capture() {
        capture
            .record(String::from_utf8_lossy(&bytes).into_owned())
            .await;
    }
    if tx.is_closed() {
        return;
    }
    let _ = tx.send(WireEvent::Bytes(bytes)).await;
}

pub(crate) enum WireEvent {
    Bytes(Bytes),
    File(Arc<super::Spool>),
    /// Ends the body with a transport error instead of a clean EOF, so the client observes the
    /// same interruption that cut the upstream stream.
    Abort,
}

impl WireEvent {
    pub(crate) fn plain(data: &str) -> Self {
        let mut frame = Vec::with_capacity(data.len() + 8);
        for line in data.split('\n') {
            frame.extend_from_slice(b"data: ");
            frame.extend_from_slice(line.as_bytes());
            frame.push(b'\n');
        }
        frame.push(b'\n');
        Self::Bytes(frame.into())
    }

    pub(crate) fn json_with_payload(
        name: Option<&str>,
        data: &Value,
        payload: Option<&Payload>,
    ) -> io::Result<Self> {
        if payload.is_some() {
            let mut spool = SpoolWriter::output()?;
            write_frame(&mut spool, name, data, payload)?;
            Ok(Self::File(Arc::new(spool.finish()?)))
        } else {
            let mut frame = Vec::with_capacity(256);
            write_frame(&mut frame, name, data, None)?;
            Ok(Self::Bytes(frame.into()))
        }
    }
}

fn write_frame(
    writer: &mut impl Write,
    name: Option<&str>,
    data: &Value,
    payload: Option<&Payload>,
) -> io::Result<()> {
    if let Some(name) = name {
        writeln!(writer, "event: {name}")?;
    }
    writer.write_all(b"data: ")?;
    write_json(writer, data, payload)?;
    writer.write_all(b"\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames_from_chunks(chunks: Vec<&'static [u8]>) -> Frames {
        Frames {
            chunks: Box::pin(futures_util::stream::iter(
                chunks
                    .into_iter()
                    .map(|chunk| Ok::<Bytes, reqwest::Error>(Bytes::from_static(chunk))),
            )),
            payload: Arc::new(Payload::default()),
            chunk: Bytes::new(),
            chunk_pos: 0,
            chunk_utf8_complete: false,
            idle_ms: 5_000,
            idle_sleep: None,
            bytes: 0,
            skip_lf: false,
            utf8_tail: Vec::new(),
            line: Line::start(),
            name: String::new(),
            data: Data::Empty,
            scratch_buf: Vec::new(),
            has_data: false,
            text_only: false,
            first: true,
        }
    }

    #[tokio::test]
    async fn multiline_first_event_and_subsequent_multiline_event_decode_cleanly() {
        let mut frames = frames_from_chunks(vec![
            b"data: {\"x\":\ndata: 1}\n\ndata: {\"y\":\ndata: 2}\n\n",
        ]);
        let first = frames
            .next()
            .await
            .expect("first multiline frame should not fail")
            .expect("expected first frame");
        assert_eq!(first.event, "message");
        assert_eq!(
            first.data.into_json().expect("valid JSON in first frame"),
            serde_json::json!({"x": 1})
        );

        let second = frames
            .next()
            .await
            .expect("second multiline frame should not fail")
            .expect("expected second frame");
        assert_eq!(second.event, "message");
        assert_eq!(
            second.data.into_json().expect("valid JSON in second frame"),
            serde_json::json!({"y": 2})
        );

        assert!(frames.next().await.expect("eof should succeed").is_none());
    }
}
