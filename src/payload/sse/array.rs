//! Turns a JSON array of a Gemini stream into SSE frames, and nothing else. [`Frames`](super::Frames)
//! still owns backpressure, idle timeouts, UTF-8 validation, frame limits and large images.

use bytes::Bytes;
use futures_util::{StreamExt, TryStreamExt, stream};
use std::io;

pub(crate) fn into_sse(response: reqwest::Response) -> reqwest::Response {
    // Some gateways label either representation application/json. Trust the first
    // non-whitespace byte, not the requested representation or Content-Type.
    let mut framing = Framing::default();
    let chunks = crate::request_capture::body_of(response)
        .map_ok(Some)
        .chain(stream::once(async { Ok(None) }))
        .map(move |chunk| match chunk.map_err(io::Error::other)? {
            Some(chunk) => framing.push(chunk),
            None if matches!(framing.phase, Phase::Sse | Phase::End) => Ok(Bytes::new()),
            None => Err(invalid("incomplete Gemini JSON stream")),
        });
    reqwest::Response::from(axum::http::Response::new(reqwest::Body::wrap_stream(
        chunks,
    )))
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[derive(Default)]
enum Phase {
    #[default]
    Detect,
    Sse,
    First,
    Next,
    Object,
    Separator,
    End,
}

#[derive(Default)]
struct Framing {
    phase: Phase,
    bom: usize,
    single: bool,
    depth: usize,
    quoted: bool,
    escaped: bool,
}

impl Framing {
    fn push(&mut self, chunk: Bytes) -> io::Result<Bytes> {
        if matches!(self.phase, Phase::Sse) {
            return Ok(chunk);
        }
        let mut out = Vec::new();
        let mut start = 0;
        for (i, &byte) in chunk.iter().enumerate() {
            if matches!(self.phase, Phase::Object) {
                if self.quoted {
                    if byte < 0x20 {
                        return Err(invalid("control byte in Gemini JSON string"));
                    }
                    if self.escaped {
                        self.escaped = false;
                    } else if byte == b'\\' {
                        self.escaped = true;
                    } else if byte == b'"' {
                        self.quoted = false;
                    }
                    continue;
                }
                match byte {
                    b'"' => self.quoted = true,
                    b'{' => self.depth += 1,
                    b'}' => {
                        self.depth -= 1;
                        if self.depth == 0 {
                            // A provider may wait for the client before sending even the
                            // next comma. Release the object at its own closing brace.
                            out.extend_from_slice(&chunk[start..=i]);
                            out.extend_from_slice(b"\n\n");
                            self.phase = if self.single {
                                Phase::End
                            } else {
                                Phase::Separator
                            };
                        }
                    }
                    b'\r' | b'\n' => {
                        out.extend_from_slice(&chunk[start..i]);
                        out.push(b' ');
                        start = i + 1;
                    }
                    _ => {}
                }
                continue;
            }
            if matches!(self.phase, Phase::Detect) {
                const BOM: &[u8] = b"\xef\xbb\xbf";
                if BOM.get(self.bom) == Some(&byte) {
                    self.bom += 1;
                    continue;
                }
                if self.bom != 0 && self.bom != BOM.len() {
                    return Err(invalid("invalid Gemini stream byte order mark"));
                }
            }
            if matches!(byte, b' ' | b'\t' | b'\r' | b'\n') {
                continue;
            }
            match (&self.phase, byte) {
                (Phase::Detect, b'[') => self.phase = Phase::First,
                (Phase::First | Phase::Separator, b']') => self.phase = Phase::End,
                (Phase::Separator, b',') => self.phase = Phase::Next,
                (Phase::Detect | Phase::First | Phase::Next, b'{') => {
                    // Also accept a single JSON response from a non-streaming image route.
                    self.single = matches!(self.phase, Phase::Detect);
                    self.phase = Phase::Object;
                    self.depth = 1;
                    out.extend_from_slice(b"data: ");
                    start = i;
                }
                (Phase::Detect, _) => {
                    self.phase = Phase::Sse;
                    return Ok(chunk.slice(i..));
                }
                _ => return Err(invalid("invalid Gemini stream array delimiter or element")),
            }
        }
        if matches!(self.phase, Phase::Object) {
            if out.is_empty() {
                return Ok(chunk);
            }
            out.extend_from_slice(&chunk[start..]);
        }
        Ok(out.into())
    }
}
