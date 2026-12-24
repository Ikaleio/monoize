//! Skips the decoding of input items that the previous request of a session already had.
//!
//! A client without `previous_response_id` sends the whole conversation again in every turn. The
//! bookmark keeps the bytes that its input began with, by their hash, and the nodes behind them.

use crate::app::AppState;
use crate::error::AppResult;
use crate::keyed_hash::{Digest, digest_bytes};
use crate::payload::{self, JsonBody};
use crate::urp::{
    Node, Request, Transcript,
    codec::{Malformed, responses},
};
use crate::urp_spine::decode_after;
use axum::body::{Body, Bytes};
use axum::extract::{self, FromRequest};
use axum::http::header;
use futures_util::StreamExt;
use serde_json::Value;
use std::collections::VecDeque;
use std::ops::Range;
use std::sync::{Arc, Mutex};

const MAX_WIRE: usize = 32 * 1024 * 1024;
const CACHE_BYTES: usize = 128 * 1024 * 1024;
/// A client may still change its last items in the next turn, for example to move a cache marker.
const LOOSE_ITEMS: usize = 3;
/// A shorter input is not worth a bookmark.
const MIN_ITEMS: usize = 8;
type Key = (Digest, String);

struct WireBookmark {
    raw_prefix_len: usize,
    raw_prefix_hash: Digest,
    /// The conversation behind the prefix. Each turn adds the part that became stable in it.
    decoded: Vec<Arc<Transcript>>,
}

impl WireBookmark {
    fn compact(&self, raw: &[u8], start: usize) -> Option<(Value, usize)> {
        let end = start + self.raw_prefix_len;
        let rest = punct(raw, end, b',')?;
        if digest_bytes(&raw[start..end]) != self.raw_prefix_hash {
            return None;
        }
        let mut compact = Vec::with_capacity(start + raw.len() - rest);
        compact.extend_from_slice(&raw[..start]);
        compact.extend_from_slice(&raw[rest..]);
        let body = serde_json::from_slice(&compact).ok()?;
        let next = stable_end(raw, rest, &body, LOOSE_ITEMS)?;
        Some((body, if next == rest { end } else { next }))
    }

    fn charge(&self) -> usize {
        let nodes: usize = self.decoded.iter().map(|part| part.nodes.len()).sum();
        self.raw_prefix_len + nodes * size_of::<Node>()
    }
}

static CACHE: Mutex<VecDeque<(Key, Arc<WireBookmark>)>> = Mutex::new(VecDeque::new());
fn remember(key: Key, bookmark: WireBookmark) {
    let mut retired = Vec::new();
    let mut cache = CACHE.lock().unwrap();
    if let Some(pos) = cache.iter().position(|(k, _)| *k == key) {
        retired.push(cache.remove(pos).unwrap());
    }
    cache.push_back((key, Arc::new(bookmark)));
    let mut bytes: usize = cache.iter().map(|(_, b)| b.charge()).sum();
    while cache.len() > 1024 || bytes > CACHE_BYTES {
        let old = cache.pop_front().unwrap();
        bytes -= old.1.charge();
        retired.push(old);
    }
}

pub(super) struct Prefix {
    key: Key,
    raw: Bytes,
    range: Range<usize>,
    previous: Option<Arc<WireBookmark>>,
}

impl Prefix {
    pub(super) fn full_input(&self) -> Option<Value> {
        self.previous.as_ref()?;
        Some(serde_json::from_slice(&self.raw).expect("verified prefix and JSON tail"))
    }

    pub(super) fn decode(self, mut body: Value) -> Result<Request, Malformed> {
        let items = body["input"].as_array_mut().unwrap();
        let loose = items.split_off(items.len().saturating_sub(LOOSE_ITEMS));
        let stable = std::mem::replace(items, loose);
        let mut decoded = self
            .previous
            .map_or_else(Vec::new, |bookmark| bookmark.decoded.clone());
        let grows = !stable.is_empty();
        if grows {
            decoded.push(Arc::new(responses::read_items(stable)));
        }
        let request = decode_after(&decoded, body)?;
        let bookmark = WireBookmark {
            raw_prefix_len: self.range.len(),
            raw_prefix_hash: digest_bytes(&self.raw[self.range]),
            decoded,
        };
        if grows && bookmark.charge() <= CACHE_BYTES {
            remember(self.key, bookmark);
        }
        Ok(request)
    }
}

fn punct(raw: &[u8], mut pos: usize, expected: u8) -> Option<usize> {
    while matches!(raw.get(pos), Some(b' ' | b'\n' | b'\r' | b'\t')) {
        pos += 1;
    }
    (*raw.get(pos)? == expected).then_some(pos + 1)
}

fn field(raw: &[u8], pos: usize) -> Option<(&str, usize)> {
    let mut keys = serde_json::Deserializer::from_slice(&raw[pos..]).into_iter::<&str>();
    let key = keys.next()?.ok()?;
    Some((key, punct(raw, pos + keys.byte_offset(), b':')?))
}

fn skip(raw: &[u8], pos: usize) -> Option<usize> {
    let mut values =
        serde_json::Deserializer::from_slice(&raw[pos..]).into_iter::<serde::de::IgnoredAny>();
    values.next()?.ok()?;
    Some(pos + values.byte_offset())
}

fn input_start(raw: &[u8]) -> Option<usize> {
    let mut pos = punct(raw, 0, b'{')?;
    loop {
        let (name, value) = field(raw, pos)?;
        if name == "input" {
            return punct(raw, value, b'[');
        }
        pos = punct(raw, skip(raw, value)?, b',')?;
    }
}

fn stable_end(raw: &[u8], mut pos: usize, body: &Value, minimum: usize) -> Option<usize> {
    let items = body.get("input")?.as_array()?;
    if items.len() < minimum
        || !body.get("model")?.is_string()
        || body
            .get("previous_response_id")
            .is_some_and(|id| !id.is_null())
        || payload::contains_spool_marker(body)
    {
        return None;
    }
    let mut end = pos;
    for i in 0..items.len() {
        if i > 0 {
            pos = punct(raw, pos, b',')?;
        }
        pos = skip(raw, pos)?;
        if i + 1 + LOOSE_ITEMS == items.len() {
            end = pos;
        }
    }
    pos = punct(raw, pos, b']')?;
    // Reject duplicate top-level input keys, including escaped spellings.
    while let Some(next) = punct(raw, pos, b',') {
        let (key, value) = field(raw, next)?;
        if key == "input" {
            return None;
        }
        pos = skip(raw, value)?;
    }
    punct(raw, pos, b'}')?;
    Some(end)
}

async fn buffer(
    request: &mut extract::Request,
    hint: Option<usize>,
    limit: usize,
) -> Option<Bytes> {
    let mut stream = std::mem::take(request.body_mut()).into_data_stream();
    let mut buf = Vec::with_capacity(hint.unwrap_or(8192).min(limit));
    while let Some(chunk) = stream.next().await {
        match chunk {
            Ok(bytes) if buf.len() + bytes.len() < limit => buf.extend_from_slice(&bytes),
            rest => {
                let head = futures_util::stream::iter([Ok(Bytes::from(buf)), rest]);
                *request.body_mut() = Body::from_stream(head.chain(stream));
                return None;
            }
        }
    }
    let raw = Bytes::from(buf);
    *request.body_mut() = Body::from(raw.clone());
    Some(raw)
}

pub(super) async fn read(
    mut request: extract::Request,
    state: &AppState,
    auth: &crate::auth::AuthResult,
) -> AppResult<(Value, Option<Prefix>)> {
    let full = async |req| {
        JsonBody::from_request(req, state)
            .await
            .map(|JsonBody(body)| (body, None))
    };
    let Some(session) = super::extract_client_session_id(request.headers()) else {
        return full(request).await;
    };
    let limit = payload::http_limit(true).min(payload::spool_limit() as usize);
    let length = request
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|s| s.to_str().ok()?.parse::<usize>().ok());
    if length.is_some_and(|n| n >= MAX_WIRE || n > limit)
        || !request
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|s| s.to_str().ok()?.parse::<mime::Mime>().ok())
            .is_some_and(|m| m.type_() == mime::APPLICATION && m.subtype() == mime::JSON)
        || payload::current().is_none_or(|p| !p.is_empty())
    {
        return full(request).await;
    }
    let Some(raw) = buffer(&mut request, length, limit.min(MAX_WIRE)).await else {
        return full(request).await;
    };
    let key = (crate::upstream_websocket::principal(auth), session);
    match parse(raw, key) {
        Some(parsed) => Ok(parsed),
        None => full(request).await,
    }
}

/// Parses a body in memory, without the items that the last request of the session had. `None`
/// leaves the body to [`JsonBody`].
fn parse(raw: Bytes, key: Key) -> Option<(Value, Option<Prefix>)> {
    let start = input_start(&raw)?;
    let has_marker = |bytes: &[u8]| memchr::memmem::find(bytes, b"~monoize-spool:").is_some();
    let previous = CACHE
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|(k, _)| *k == key)
        .map(|(_, b)| b.clone());
    if let Some((known, (body, end))) = previous
        .as_ref()
        .and_then(|b| Some((b, b.compact(&raw, start)?)))
    {
        // The known bytes hold no marker, but one could reach into them from either side.
        let head_end = (start + 32).min(raw.len());
        let tail_start = (start + known.raw_prefix_len).saturating_sub(32);
        if has_marker(&raw[..head_end]) || has_marker(&raw[tail_start..]) {
            return None;
        }
        let prefix = Prefix {
            key,
            raw,
            range: start..end,
            previous,
        };
        return Some((body, Some(prefix)));
    }
    if has_marker(&raw) {
        return None;
    }
    // `raw` is already buffered in memory (< 32 MiB) and verified free of
    // literal spool markers. Parse directly so >64 KiB inline images do not
    // spill to disk spools and invalidate the bookmark for all subsequent turns.
    let body = serde_json::from_slice::<Value>(&raw).ok()?;
    let prefix = stable_end(&raw, start, &body, MIN_ITEMS).map(|end| Prefix {
        key,
        raw,
        range: start..end,
        previous: None,
    });
    Some((body, prefix))
}
