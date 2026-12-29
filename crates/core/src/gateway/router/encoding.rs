//! Pull only as much compressed data as the downstream reader needs. A slow
//! sender must not occupy a blocking worker or fill a queue of decoded bytes.
use crate::payload::CHUNK;
use crate::resources::memory::{Charge, Kind};
use async_compression::tokio::bufread::{GzipDecoder, ZstdDecoder};
use async_compression::zstd::DParameter;
use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, StatusCode, header};
use futures_util::{StreamExt, stream};
use std::io;
use tokio::io::AsyncRead;
use tokio::sync::Semaphore;
use tokio_util::io::{ReaderStream, StreamReader};

const WINDOW_LOG: u32 = 23;
static DECODERS: Semaphore = Semaphore::const_new(16);

pub(super) enum Codec {
    Zstd,
    Gzip,
}

impl Codec {
    pub(super) fn parse(headers: &HeaderMap) -> Result<Option<Self>, StatusCode> {
        let mut values = headers.get_all(header::CONTENT_ENCODING).iter();
        let unsupported = StatusCode::UNSUPPORTED_MEDIA_TYPE;
        let value = values
            .next()
            .unwrap()
            .to_str()
            .map_err(|_| unsupported)?
            .trim();
        if values.next().is_some() {
            return Err(unsupported);
        }
        if value.eq_ignore_ascii_case("zstd") {
            Ok(Some(Self::Zstd))
        } else if value.eq_ignore_ascii_case("gzip") || value.eq_ignore_ascii_case("x-gzip") {
            Ok(Some(Self::Gzip))
        } else if value.eq_ignore_ascii_case("identity") {
            Ok(None)
        } else {
            Err(unsupported)
        }
    }

    pub(super) fn decode(self, body: Body) -> Option<Body> {
        let permit = DECODERS.try_acquire().ok()?;
        let window = match self {
            Self::Zstd => 1 << WINDOW_LOG,
            Self::Gzip => 32 * 1024,
        };
        let charge = Charge::reserve(Kind::Work, window + 8 * CHUNK)?;
        // Yield on input as well as output: skippable frames can consume an
        // entire upload without producing even one byte.
        let input = stream::unfold(
            (body.into_data_stream(), Bytes::new()),
            |(mut stream, mut bytes)| async move {
                if bytes.is_empty() {
                    match stream.next().await? {
                        Ok(chunk) => bytes = chunk,
                        Err(error) => return Some((Err(io::Error::other(error)), (stream, bytes))),
                    }
                }
                tokio::task::yield_now().await;
                let chunk = bytes.split_to(bytes.len().min(CHUNK));
                Some((Ok(chunk), (stream, bytes)))
            },
        );
        let input = StreamReader::new(input);
        // Read through the final frame and reject a truncated or corrupt tail.
        let reader: std::pin::Pin<Box<dyn AsyncRead + Send>> = match self {
            Self::Zstd => {
                let mut decoder =
                    ZstdDecoder::with_params(input, &[DParameter::window_log_max(WINDOW_LOG)]);
                decoder.multiple_members(true);
                Box::pin(decoder)
            }
            Self::Gzip => {
                let mut decoder = GzipDecoder::new(input);
                decoder.multiple_members(true);
                Box::pin(decoder)
            }
        };
        let chunks = ReaderStream::with_capacity(reader, CHUNK).then(move |chunk| {
            let _resources = (&permit, &charge);
            async move {
                tokio::task::yield_now().await;
                chunk.map_err(classify)
            }
        });
        Some(Body::from_stream(chunks))
    }
}

fn classify(error: io::Error) -> io::Error {
    // The Rust zstd reader turns libzstd's numeric code into just its name.
    use zstd::zstd_safe::{get_error_name, zstd_sys::ZSTD_ErrorCode};
    let limit = ZSTD_ErrorCode::ZSTD_error_frameParameter_windowTooLarge as usize;
    if error.to_string() == get_error_name(limit.wrapping_neg()) {
        io::ErrorKind::FileTooLarge.into()
    } else {
        error
    }
}
