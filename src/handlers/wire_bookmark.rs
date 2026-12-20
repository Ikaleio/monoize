use super::*;
use crate::keyed_hash::{Digest, digest_bytes};
use crate::payload::{self, JsonBody};
use axum::body::{Body, Bytes};
use axum::http::header;
use futures_util::StreamExt;
use std::collections::VecDeque;
use std::mem::size_of_val;
use std::ops::Range;
use std::sync::Mutex;

const MAX_WIRE: usize = 32 * 1024 * 1024;
const CACHE_BYTES: usize = 128 * 1024 * 1024;
type Key = (Digest, String);

struct WireBookmark {
    raw_prefix_len: usize,
    raw_prefix_hash: Digest,
    decoded_nodes: Arc<[urp::Node]>,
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
        let next = stable_end(raw, rest, &body, 3)?;
        Some((body, if next == rest { end } else { next }))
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
    let charge = |b: &WireBookmark| b.raw_prefix_len + size_of_val(b.decoded_nodes.as_ref());
    let mut bytes: usize = cache.iter().map(|(_, b)| charge(b)).sum();
    while cache.len() > 1024 || bytes > CACHE_BYTES {
        let old = cache.pop_front().unwrap();
        bytes -= charge(&old.1);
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

    pub(super) fn decode(self, mut body: Value) -> AppResult<urp::UrpRequest> {
        let protocol = DownstreamProtocol::Responses;
        let items = body["input"].as_array_mut().unwrap();
        let stable = items.len().saturating_sub(3);
        // One item can produce zero, one or many nodes. Decode the newly stable
        // items separately rather than inferring a node index from an item count.
        let added = if stable > 0 {
            let tail = items.split_off(stable);
            let new_items = std::mem::replace(items, tail);
            let mut delta = json!({"model": body["model"]});
            delta["input"] = Value::Array(new_items);
            decode_urp_body_owned(protocol, delta)?.input
        } else {
            Vec::new()
        };
        let mut req = decode_urp_body_owned(protocol, body)?;
        let at = req
            .input
            .iter()
            .take_while(|n| n.is_responses_instruction())
            .count();
        let prior = self
            .previous
            .as_ref()
            .map_or(&[][..], |b| b.decoded_nodes.as_ref());
        let count = prior.len() + added.len();
        req.input.splice(at..at, prior.iter().cloned().chain(added));
        let decoded = &req.input[at..at + count];
        if stable > 0 && self.range.len() + size_of_val(decoded) <= CACHE_BYTES {
            remember(
                self.key,
                WireBookmark {
                    raw_prefix_len: self.range.len(),
                    raw_prefix_hash: digest_bytes(&self.raw[self.range]),
                    decoded_nodes: Arc::from(decoded),
                },
            );
        }
        Ok(req)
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
    for (i, item) in items.iter().enumerate() {
        // Signature transport can associate a reasoning item with a call on
        // the other side of the cut, and must be decoded as one sequence.
        if crate::urp_spine::is_envelope_reasoning_item(item) {
            return None;
        }
        if i > 0 {
            pos = punct(raw, pos, b',')?;
        }
        pos = skip(raw, pos)?;
        if i + 4 == items.len() {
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

async fn buffer(request: &mut Request, hint: Option<usize>, limit: usize) -> Option<Bytes> {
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
    mut request: Request,
    state: &AppState,
    auth: &crate::auth::AuthResult,
) -> AppResult<(Value, Option<Prefix>)> {
    let full = async |req| {
        JsonBody::from_request(req, state)
            .await
            .map(|JsonBody(body)| (body, None))
    };
    let Some(session) = extract_client_session_id(request.headers()) else {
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
    let Some(start) = input_start(&raw) else {
        return full(request).await;
    };
    let key = (crate::upstream_websocket::principal(auth), session);
    let previous = CACHE
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|(k, _)| *k == key)
        .map(|(_, b)| b.clone());
    if let Some((prev, (body, end))) = previous
        .as_ref()
        .and_then(|b| Some((b, b.compact(&raw, start)?)))
    {
        let verified_end = start + prev.raw_prefix_len;
        let head_end = (start + 32).min(raw.len());
        let tail_start = verified_end.saturating_sub(32);
        if memchr::memmem::find(&raw[..head_end], b"~monoize-spool:").is_none()
            && memchr::memmem::find(&raw[tail_start..], b"~monoize-spool:").is_none()
        {
            return Ok((
                body,
                Some(Prefix {
                    key,
                    raw,
                    range: start..end,
                    previous,
                }),
            ));
        }
        return full(request).await;
    }
    if memchr::memmem::find(&raw, b"~monoize-spool:").is_some() {
        return full(request).await;
    }
    // `raw` is already buffered in memory (< 32 MiB) and verified free of
    // literal spool markers. Parse directly so >64 KiB inline images do not
    // spill to disk spools and invalidate the bookmark for all subsequent turns.
    if let Ok(body) = serde_json::from_slice::<Value>(&raw) {
        let prefix = stable_end(&raw, start, &body, 8).map(|end| Prefix {
            key,
            raw,
            range: start..end,
            previous: None,
        });
        return Ok((body, prefix));
    }
    full(request).await
}
