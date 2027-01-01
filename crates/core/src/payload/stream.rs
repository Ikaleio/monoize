use super::{
    CHUNK, ReadError, SPOOL_IO_CHUNK, Spool, SpoolWriter, acquire_spool_io_permit, contains_large,
    current, json,
};
use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use serde_json::Value;
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::sync::Arc;

/// Pull-based async stream over a byte range of a `Spool`. Never holds a
/// blocking thread across consumer backpressure: each pull issues one bounded
/// `pread` of at most `SPOOL_IO_CHUNK` bytes.
pub(crate) fn file_stream(
    spool: Arc<Spool>,
    range: std::ops::Range<u64>,
) -> io::Result<impl Stream<Item = io::Result<Bytes>> + Send + 'static> {
    let end = range.end.min(spool.len());
    let start = range.start.min(end);
    Ok(futures_util::stream::try_unfold(
        (spool, start, end),
        |(spool, pos, end)| async move {
            if pos >= end {
                return Ok(None);
            }
            let to_read = (end - pos).min(SPOOL_IO_CHUNK as u64) as usize;
            let spool_ref = spool.clone();
            let _permit = acquire_spool_io_permit().await;
            let chunk = tokio::task::spawn_blocking(move || -> io::Result<Bytes> {
                let mut buf = vec![0u8; to_read];
                let n = spool_ref.read_at(pos, &mut buf)?;
                buf.truncate(n);
                Ok(Bytes::from(buf))
            })
            .await
            .map_err(io::Error::other)??;
            if chunk.is_empty() {
                return Ok(None);
            }
            let next_pos = pos + chunk.len() as u64;
            Ok(Some((chunk, (spool, next_pos, end))))
        },
    ))
}

async fn next_json_segment_chunk(
    queue: &mut VecDeque<json::JsonSegment>,
) -> io::Result<Option<Bytes>> {
    loop {
        match queue.front_mut() {
            None => return Ok(None),
            Some(json::JsonSegment::Bytes(_)) => {
                let Some(json::JsonSegment::Bytes(bytes)) = queue.pop_front() else {
                    unreachable!()
                };
                if !bytes.is_empty() {
                    return Ok(Some(bytes));
                }
            }
            Some(json::JsonSegment::Spool { source, offset }) => {
                if *offset >= source.len() {
                    queue.pop_front();
                    continue;
                }
                let source_ref = source.clone();
                let source_len = source_ref.len();
                let read_offset = *offset;
                let to_read = ((source_len - read_offset) as usize).min(SPOOL_IO_CHUNK);
                let _permit = acquire_spool_io_permit().await;
                let (chunk, consumed) =
                    tokio::task::spawn_blocking(move || -> io::Result<(Bytes, u64)> {
                        let mut raw = vec![0u8; to_read];
                        let n = source_ref.read_at(read_offset, &mut raw)?;
                        if n == 0 {
                            return Ok((Bytes::new(), 0));
                        }
                        if !source_ref.needs_escape() {
                            raw.truncate(n);
                            return Ok((Bytes::from(raw), n as u64));
                        }
                        let mut escaped = Vec::with_capacity(n + 64);
                        json::write_escaped(&mut escaped, &raw[..n])?;
                        Ok((Bytes::from(escaped), n as u64))
                    })
                    .await
                    .map_err(io::Error::other)??;
                if consumed == 0 {
                    queue.pop_front();
                    continue;
                }
                if let Some(json::JsonSegment::Spool { offset, .. }) = queue.front_mut() {
                    *offset += consumed;
                    if *offset >= source_len {
                        queue.pop_front();
                    }
                }
                if !chunk.is_empty() {
                    return Ok(Some(chunk));
                }
            }
        }
    }
}

/// Pull-based async JSON serializer that expands `SpoolText` markers on demand
/// without ever parking a blocking thread on channel backpressure.
pub(crate) fn json_stream(value: Value) -> impl Stream<Item = io::Result<Bytes>> + Send + 'static {
    let payload = current();
    let segments = json::build_segments(&value, payload.as_deref());
    drop(value);
    let initial = match segments {
        Ok(segments) => (Some(segments), None),
        Err(error) => (None, Some(error)),
    };
    futures_util::stream::try_unfold(initial, |(mut segments, mut init_err)| async move {
        if let Some(error) = init_err.take() {
            return Err(error);
        }
        let Some(queue) = segments.as_mut() else {
            return Ok(None);
        };
        Ok(next_json_segment_chunk(queue)
            .await?
            .map(|chunk| (chunk, (segments, None))))
    })
}

pub(crate) fn json_response(value: Value) -> axum::response::Response {
    use axum::response::IntoResponse;
    if !contains_large(&value) {
        return axum::Json(value).into_response();
    }
    (
        [(axum::http::header::CONTENT_TYPE, "application/json")],
        axum::body::Body::from_stream(json_stream(value)),
    )
        .into_response()
}

pub(crate) fn http_limit(large: bool) -> usize {
    match crate::runtime_settings::current().http_body_max_bytes {
        0 if large => crate::resources::REQUEST_LIMIT,
        0 => 128 * 1024 * 1024,
        limit => limit,
    }
}

pub(crate) fn large_route(method: &axum::http::Method, path: &str) -> bool {
    method == axum::http::Method::POST
        && (matches!(
            path.strip_prefix("/api").unwrap_or(path),
            "/v1/urp"
                | "/v1/responses"
                | "/v1/responses/compact"
                | "/v1/codex/responses"
                | "/v1/chat/completions"
                | "/v1/messages"
                | "/v1/messages/count_tokens"
                | "/v1/images/generations"
                | "/v1/images/edits"
                | "/v1/embeddings"
                | "/v1/rerank"
                | "/v1/systemone"
                | "/v1/decisions"
                | "/v1beta/decisions"
        ) || crate::handlers::gemini::model_tail(path).is_some())
}

pub(crate) fn ingress_busy(message: &'static str) -> crate::error::AppError {
    use axum::http::{StatusCode, header};
    let mut error =
        crate::error::AppError::new(StatusCode::SERVICE_UNAVAILABLE, "overloaded", message)
            .with_type("server_error");
    error
        .forwarded_headers
        .push((header::RETRY_AFTER, header::HeaderValue::from_static("1")));
    error
}

pub(crate) fn body_failure(error: &dyn std::error::Error) -> Option<crate::error::AppError> {
    use crate::error::AppError;
    use axum::http::StatusCode;
    let mut cause = error.source();
    while let Some(source) = cause {
        let kind = source.downcast_ref::<io::Error>().map(io::Error::kind);
        if source.is::<http_body_util::LengthLimitError>()
            || kind == Some(io::ErrorKind::FileTooLarge)
        {
            return Some(AppError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "request_too_large",
                "request body exceeds the configured size limit",
            ));
        }
        if kind == Some(io::ErrorKind::ResourceBusy) {
            return Some(ingress_busy("request decoder capacity exhausted"));
        }
        if kind == Some(io::ErrorKind::TimedOut) {
            return Some(AppError::new(
                StatusCode::REQUEST_TIMEOUT,
                "request_timeout",
                "request body timed out",
            ));
        }
        cause = source.source();
    }
    None
}

pub(crate) struct JsonBody(pub(crate) Value);

impl<S: Send + Sync> axum::extract::FromRequest<S> for JsonBody {
    type Rejection = crate::error::AppError;

    async fn from_request(
        request: axum::extract::Request,
        _state: &S,
    ) -> Result<Self, Self::Rejection> {
        use crate::error::AppError;
        use axum::http::{StatusCode, header};
        if !request
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<mime::Mime>().ok())
            .is_some_and(|mime| {
                mime.type_() == mime::APPLICATION
                    && (mime.subtype() == mime::JSON || mime.suffix() == Some(mime::JSON))
            })
        {
            return Err(AppError::new(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "invalid_json",
                "expected a JSON content type",
            ));
        }
        let payload = current().ok_or_else(|| {
            AppError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "missing_payload_scope",
                "payload storage is unavailable",
            )
        })?;
        let limit = http_limit(true);
        let content_length = request
            .headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse::<usize>().ok());
        if let Some(len) = content_length
            && len > limit
        {
            return Err(AppError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "request_too_large",
                format!("body exceeds {limit} bytes"),
            ));
        }
        let stream = request
            .into_body()
            .into_data_stream()
            .map(|chunk| chunk.map_err(ReadError::Incoming));
        json::read_request_json(stream, payload, limit, content_length)
            .await
            .map(Self)
            .map_err(|error| {
                if let ReadError::Incoming(source) = &error
                    && let Some(failure) = body_failure(source)
                {
                    return failure;
                }
                let (status, code) = match error {
                    ReadError::Limit(_) | ReadError::JsonLimit { .. } => {
                        (StatusCode::PAYLOAD_TOO_LARGE, "request_too_large")
                    }
                    ReadError::Spool(_) => {
                        (StatusCode::INSUFFICIENT_STORAGE, "payload_spool_failed")
                    }
                    _ => (StatusCode::BAD_REQUEST, "invalid_json"),
                };
                AppError::new(status, code, error.to_string())
            })
    }
}

pub fn spool_utf8(reader: impl Read) -> io::Result<String> {
    let payload = current().ok_or_else(|| io::Error::other("missing payload scope"))?;
    let mut out = SpoolWriter::new()?;
    read_utf8_chunks(reader, |chunk| out.write_all(chunk.as_bytes()))?;
    Ok(payload.insert(out.finish()?))
}

/// Text that did not come out of a JSON body, such as the content of a file. What looks like a
/// marker in it goes to a spool of its own, so that it cannot refer to another text of the request.
pub fn literal(text: String) -> io::Result<String> {
    if !json::contains_prefix(text.as_bytes()) || current().is_none() {
        return Ok(text);
    }
    spool_utf8(text.as_bytes())
}

/// Writes a large text anew without holding all of it. `change` gets each piece, and an empty last
/// one with `true`.
pub fn rewrite_large(text: &str, mut change: impl FnMut(&mut String, bool)) -> io::Result<String> {
    let payload = current().ok_or_else(|| io::Error::other("missing payload scope"))?;
    let mut out = SpoolWriter::new()?;
    let mut write = |piece: &str, is_last| {
        let mut piece = piece.to_owned();
        change(&mut piece, is_last);
        out.write_all(piece.as_bytes())
    };
    read_utf8_chunks(super::text_reader(text)?, |piece| write(piece, false))?;
    write("", true)?;
    Ok(payload.insert(out.finish()?))
}

pub(crate) fn read_utf8_chunks(
    mut reader: impl Read,
    mut visit: impl FnMut(&str) -> io::Result<()>,
) -> io::Result<()> {
    let mut chunk = vec![0; CHUNK + 3];
    let mut carry = 0;
    loop {
        let n = reader.read(&mut chunk[carry..])?;
        if n == 0 {
            if carry != 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "truncated UTF-8",
                ));
            }
            return Ok(());
        }
        let len = carry + n;
        let text = match std::str::from_utf8(&chunk[..len]) {
            Ok(text) => text,
            Err(error) if error.error_len().is_none() => {
                std::str::from_utf8(&chunk[..error.valid_up_to()]).expect("valid UTF-8 prefix")
            }
            Err(error) => return Err(io::Error::new(io::ErrorKind::InvalidData, error)),
        };
        visit(text)?;
        let valid = text.len();
        chunk.copy_within(valid..len, 0);
        carry = len - valid;
    }
}
