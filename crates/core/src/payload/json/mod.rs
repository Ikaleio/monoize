use super::{PREFIX, Payload};
use crate::resources::memory::{Charge, Kind};
use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::borrow::Cow;
use std::io::{self, Read};
use std::sync::Arc;

mod parse;
mod write;

pub use parse::data_url_header_len;
pub(crate) use parse::{JsonInput, JsonKind, spool_strings};
pub(super) use write::{JsonSegment, build_segments};
pub use write::{write_escaped, write_spooled};
pub(crate) use write::{write_json, write_json_sorted};

/// Fast in-memory single-pass JSON parsing limits. Bodies within these bounds
/// (and free of spool markers, within the global concurrent fast-parse RAM cap)
/// are parsed directly via `serde_json::from_slice` without any intermediate
/// re-serialization or temp-file creation.
const FAST_REQUEST_KNOWN_LIMIT: usize = 4 * 1024 * 1024;
const FAST_REQUEST_CHUNKED_LIMIT: usize = 2 * 1024 * 1024;
const FAST_RESPONSE_LIMIT: usize = 4 * 1024 * 1024;
/// Parsed numbers take much more memory than text. This still covers a few embeddings.
const FAST_VECTORS_LIMIT: usize = 512 * 1024;
/// Global cap on concurrent in-memory fast-parse receive buffers so bursts of
/// multi-MiB bodies fall back to streaming disk spooling instead of spiking RSS.
const FAST_PARSE_RAM_BUDGET: usize = 64 * 1024 * 1024;
const FAST_PARSE_SMALL_UNTRACKED: usize = 64 * 1024;
static FAST_PARSE_RAM_BYTES: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

struct FastParseGuard {
    reserved: usize,
    charge: Charge,
}

impl FastParseGuard {
    fn new() -> Self {
        Self {
            reserved: 0,
            charge: Charge::new(Kind::Work),
        }
    }

    fn try_reserve_up_to(&mut self, target: usize) -> bool {
        let needed = if target <= FAST_PARSE_SMALL_UNTRACKED {
            0
        } else {
            target
        };
        let Some(delta) = needed.checked_sub(self.reserved) else {
            return true;
        };
        if delta == 0 {
            return true;
        }
        let ok = FAST_PARSE_RAM_BYTES
            .try_update(
                std::sync::atomic::Ordering::Relaxed,
                std::sync::atomic::Ordering::Relaxed,
                |used| {
                    used.checked_add(delta)
                        .filter(|total| *total <= FAST_PARSE_RAM_BUDGET)
                },
            )
            .is_ok();
        if ok && !self.charge.try_grow(delta) {
            FAST_PARSE_RAM_BYTES.fetch_sub(delta, std::sync::atomic::Ordering::Relaxed);
            return false;
        }
        if ok {
            self.reserved += delta;
        } else {
            metrics::counter!("monoize_payload_fast_parse_fallback_total").increment(1);
        }
        ok
    }
}

impl Drop for FastParseGuard {
    fn drop(&mut self) {
        if self.reserved > 0 {
            FAST_PARSE_RAM_BYTES.fetch_sub(self.reserved, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// Batch size handed to `spawn_blocking` during streaming large-payload ingest
/// so Tokio async workers never block on disk I/O or multi-MiB SHA-256 while
/// also never parking a blocking thread across slow-client backpressure.
const STREAM_INGEST_BATCH: usize = 512 * 1024;

#[derive(Debug, thiserror::Error)]
pub(crate) enum ReadError {
    #[error("body exceeds {0} bytes")]
    Limit(usize),
    #[error("{component} exceeds {limit} bytes")]
    JsonLimit {
        component: &'static str,
        limit: usize,
    },
    #[error("{0}")]
    Transport(String),
    #[error("{0}")]
    Incoming(axum::Error),
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("unterminated JSON string")]
    IncompleteString,
    #[error("payload spool: {0}")]
    Spool(#[from] io::Error),
}

#[inline]
pub fn contains_prefix(bytes: &[u8]) -> bool {
    memchr::memmem::find(bytes, PREFIX.as_bytes()).is_some()
}

/// A first look for an escape that spells a letter of a marker. The same bytes also stand in text
/// about escapes, so only [`plain_markers`] tells what they mean.
fn may_escape_marker(json: &[u8]) -> bool {
    memchr::memmem::find_iter(json, br"\u00").any(|at| {
        escaped_byte(&json[at..])
            .is_some_and(|byte| byte.is_ascii_hexdigit() || PREFIX.as_bytes().contains(&byte))
    })
}

fn escaped_byte(escape: &[u8]) -> Option<u8> {
    let digits = escape.strip_prefix(br"\u00")?.get(..2)?;
    u8::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()
}

/// Whole JSON tokens in which a marker looks the same however a client spelled it. Any other escape
/// becomes a letter that no marker has.
pub(crate) fn plain_markers(json: &[u8]) -> Cow<'_, [u8]> {
    if !may_escape_marker(json) {
        return Cow::Borrowed(json);
    }
    let mut plain = Vec::with_capacity(json.len());
    let mut rest = json;
    while let Some(at) = memchr::memchr(b'\\', rest) {
        plain.extend_from_slice(&rest[..at]);
        rest = &rest[at..];
        plain.push(escaped_byte(rest).unwrap_or(b'\\'));
        let len = if rest.get(1) == Some(&b'u') { 6 } else { 2 };
        rest = rest.get(len..).unwrap_or_default();
    }
    plain.extend_from_slice(rest);
    Cow::Owned(plain)
}

/// Whether a string of this JSON text holds the prefix of a marker once it is decoded.
pub(crate) fn holds_prefix(json: &[u8]) -> bool {
    contains_prefix(&plain_markers(json))
}

/// Parses JSON that a client packed into a string. A marker in there is text of the client, so it
/// never refers to a file.
pub(crate) fn read_packed<T: DeserializeOwned>(json: &[u8]) -> Result<T, ReadError> {
    if !holds_prefix(json) || super::current().is_none() {
        return Ok(serde_json::from_slice(json)?);
    }
    Ok(serde_json::from_value(read_value(json)?)?)
}

/// Reads one JSON value from local bytes. Its large strings go to disk like those of a body.
pub(crate) fn read_value(mut reader: impl Read) -> Result<Value, ReadError> {
    let payload = super::current().unwrap_or_default();
    let mut input = JsonInput::new(payload);
    let mut buffer = vec![0; super::CHUNK];
    loop {
        match reader.read(&mut buffer)? {
            0 => return input.finish(),
            count => input.push(&buffer[..count])?,
        }
    }
}

pub(crate) async fn read_json(
    stream: impl Stream<Item = Result<Bytes, ReadError>>,
    payload: Arc<Payload>,
    limit: usize,
    kind: JsonKind,
) -> Result<Value, ReadError> {
    let fast_limit = match kind {
        JsonKind::Vectors => FAST_VECTORS_LIMIT,
        _ => FAST_RESPONSE_LIMIT,
    }
    .min(limit);
    let allow_fast = super::spool_limit() >= fast_limit as u64;
    read_stream_adaptive(stream, payload, limit, None, kind, allow_fast, fast_limit).await
}

pub(super) async fn read_request_json(
    stream: impl Stream<Item = Result<Bytes, ReadError>>,
    payload: Arc<Payload>,
    limit: usize,
    content_length: Option<usize>,
) -> Result<Value, ReadError> {
    // Large inline strings otherwise survive parsing and get copied by every
    // adapter. Switch to the shared payload reader before that expansion.
    let inline = crate::runtime_settings::current()
        .payload_memory_threshold_bytes
        .min(crate::resources::memory::target() / 1024)
        .max(super::CHUNK);
    let fast_cap = match content_length {
        Some(len) if len <= FAST_REQUEST_KNOWN_LIMIT.min(inline) => len,
        Some(_) => 0,
        None => FAST_REQUEST_CHUNKED_LIMIT.min(inline),
    }
    .min(limit);
    let allow_fast = fast_cap > 0 && super::spool_limit() >= fast_cap as u64;
    read_stream_adaptive(
        stream,
        payload,
        limit,
        content_length,
        JsonKind::Request,
        allow_fast,
        fast_cap,
    )
    .await
}

async fn read_stream_adaptive(
    stream: impl Stream<Item = Result<Bytes, ReadError>>,
    payload: Arc<Payload>,
    limit: usize,
    content_length: Option<usize>,
    kind: JsonKind,
    allow_fast: bool,
    fast_limit: usize,
) -> Result<Value, ReadError> {
    tokio::pin!(stream);
    let mut total_bytes = 0usize;

    let mut fast_guard = FastParseGuard::new();
    let allow_fast = allow_fast
        && !crate::resources::memory::under_pressure()
        && content_length
            .filter(|&len| len <= fast_limit)
            .is_none_or(|len| fast_guard.try_reserve_up_to(len));

    if allow_fast {
        let known_len = content_length.filter(|&len| len <= fast_limit);
        let initial_cap = known_len.unwrap_or(0).min(1024 * 1024);
        let mut buf = Vec::with_capacity(initial_cap);
        while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            total_bytes = total_bytes.saturating_add(chunk.len());
            if total_bytes > limit {
                return Err(ReadError::Limit(limit));
            }
            let next_len = buf.len().saturating_add(chunk.len());
            if next_len <= fast_limit && fast_guard.try_reserve_up_to(next_len) {
                if let Some(target) = known_len
                    && next_len > buf.capacity()
                    && target >= next_len
                {
                    // Avoid power-of-two doubling (e.g. 4 MiB -> 8 MiB) once
                    // the client actually delivers past the initial cap.
                    buf.reserve_exact(target - buf.len());
                }
                buf.extend_from_slice(&chunk);
                continue;
            }
            // Body exceeded the in-memory fast path or concurrent RAM budget;
            // transition cleanly to streaming `JsonInput` on bounded
            // `spawn_blocking` workers.
            let mut input = JsonInput::of(kind, payload);
            let seed = std::mem::take(&mut buf);
            drop(fast_guard);
            input = push_batch_blocking(input, vec![Bytes::from(seed), chunk]).await?;
            return drain_streaming(stream, input, total_bytes, limit).await;
        }
        if !holds_prefix(&buf) {
            let parsed = serde_json::from_slice(&buf).map_err(ReadError::from);
            drop(buf);
            drop(fast_guard);
            return parsed;
        }
        // External payload contained a spool prefix; offload `JsonInput` off
        // the async worker so external strings cannot block workers or
        // impersonate internal markers.
        let mut input = JsonInput::of(kind, payload);
        drop(fast_guard);
        let _permit = super::acquire_spool_io_permit().await;
        return tokio::task::spawn_blocking(move || -> Result<Value, ReadError> {
            input.push(&buf)?;
            drop(buf);
            input.finish()
        })
        .await
        .map_err(|error| ReadError::Spool(io::Error::other(error)))?;
    }
    drop(fast_guard);

    let input = JsonInput::of(kind, payload);
    drain_streaming(stream, input, total_bytes, limit).await
}

async fn drain_streaming(
    mut stream: std::pin::Pin<&mut impl Stream<Item = Result<Bytes, ReadError>>>,
    mut input: JsonInput,
    mut total_bytes: usize,
    limit: usize,
) -> Result<Value, ReadError> {
    let mut batch: Vec<Bytes> = Vec::with_capacity(16);
    let mut batch_bytes = 0usize;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        total_bytes = total_bytes.saturating_add(chunk.len());
        if total_bytes > limit {
            return Err(ReadError::Limit(limit));
        }
        if chunk.is_empty() {
            continue;
        }
        batch_bytes += chunk.len();
        batch.push(chunk);
        if batch_bytes >= STREAM_INGEST_BATCH {
            let to_process = std::mem::take(&mut batch);
            batch_bytes = 0;
            input = push_batch_blocking(input, to_process).await?;
        }
    }
    let remaining = batch;
    let _permit = super::acquire_spool_io_permit().await;
    tokio::task::spawn_blocking(move || -> Result<Value, ReadError> {
        for chunk in remaining {
            input.push(&chunk)?;
        }
        input.finish()
    })
    .await
    .map_err(|error| ReadError::Spool(io::Error::other(error)))?
}

async fn push_batch_blocking(
    mut input: JsonInput,
    chunks: Vec<Bytes>,
) -> Result<JsonInput, ReadError> {
    let _permit = super::acquire_spool_io_permit().await;
    tokio::task::spawn_blocking(move || -> Result<JsonInput, ReadError> {
        for chunk in chunks {
            input.push(&chunk)?;
        }
        Ok(input)
    })
    .await
    .map_err(|error| ReadError::Spool(io::Error::other(error)))?
}
