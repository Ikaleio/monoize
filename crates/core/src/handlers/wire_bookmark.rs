//! Reads an HTTP body without the input items that the previous request of its session had.

use crate::error::AppResult;
use crate::gateway::Gateway;
use crate::keyed_hash::Digest;
use crate::payload::{self, JsonBody};
use crate::urp::{Request, codec::Malformed};
use crate::urp_spine::{
    Part,
    bookmark::{self, Lead, Parsed},
    decode_after,
};
use axum::body::{Body, Bytes};
use axum::extract::{self, FromRequest};
use axum::http::header;
use futures_util::StreamExt;
use serde_json::Value;
use std::sync::Arc;

pub(super) struct Prefix {
    raw: Bytes,
    lead: Lead<Arc<Part>>,
}

impl Prefix {
    pub(super) fn full_input(&self) -> Option<Value> {
        if !self.lead.continues() {
            return None;
        }
        Some(serde_json::from_slice(&self.raw).expect("verified prefix and JSON tail"))
    }

    pub(super) fn decode(self, mut body: Value) -> Result<Request, Malformed> {
        let mut lead = self.lead;
        let items = body["input"].as_array_mut().unwrap();
        let loose = items.split_off(lead.stable);
        let stable = std::mem::replace(items, loose);
        let before = lead.known().next_back().map(|part| part.clone());
        let mut added =
            (!stable.is_empty()).then(|| Arc::new(Part::read(stable, before.as_deref())));
        let request = decode_after(lead.known().chain(&mut added), body)?;
        if let Some(part) = added {
            let bytes = lead.added() + part.head_bytes();
            lead.store(part, bytes);
        }
        Ok(request)
    }
}

async fn buffer(
    request: &mut extract::Request,
    hint: Option<usize>,
    limit: usize,
) -> Option<Bytes> {
    let mut stream = std::mem::take(request.body_mut()).into_data_stream();
    // Keep a one-frame body in its original allocation. Do not trust Content-Length
    // to tell us when the stream ends or whether a later read failed.
    let mut first = Bytes::new();
    let mut buf = Vec::new();
    while let Some(chunk) = stream.next().await {
        match chunk {
            Ok(bytes) if first.len() + buf.len() + bytes.len() < limit => {
                if buf.is_empty() && first.is_empty() {
                    first = bytes;
                    continue;
                }
                if buf.is_empty() {
                    buf.reserve(
                        hint.unwrap_or(8192)
                            .min(limit)
                            .max(first.len() + bytes.len()),
                    );
                    buf.extend_from_slice(&std::mem::take(&mut first));
                }
                buf.extend_from_slice(&bytes);
            }
            rest => {
                let prefix = if buf.is_empty() { first } else { buf.into() };
                let head = futures_util::stream::iter([Ok(prefix), rest]);
                *request.body_mut() = Body::from_stream(head.chain(stream));
                return None;
            }
        }
    }
    let raw = if buf.is_empty() { first } else { buf.into() };
    *request.body_mut() = Body::from(raw.clone());
    Some(raw)
}

pub(super) async fn read(
    mut request: extract::Request,
    state: &Gateway,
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
    if length.is_some_and(|n| n >= bookmark::MAX_TEXT || n > limit)
        || !request
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|s| s.to_str().ok()?.parse::<mime::Mime>().ok())
            .is_some_and(|m| m.type_() == mime::APPLICATION && m.subtype() == mime::JSON)
        || payload::current().is_none_or(|p| !p.is_empty())
    {
        return full(request).await;
    }
    let Some(raw) = buffer(&mut request, length, limit.min(bookmark::MAX_TEXT)).await else {
        return full(request).await;
    };
    let principal = crate::upstream_websocket::principal(auth);
    let session = crate::upstream_websocket::policy_digest(&("http_input", principal, session));
    match parse(raw, session) {
        Some(parsed) => Ok(parsed),
        None => full(request).await,
    }
}

fn parse(raw: Bytes, session: Digest) -> Option<(Value, Option<Prefix>)> {
    // `raw` is already buffered in memory. Parsing it here keeps inline images over
    // 64 KiB out of disk spools, which would hide the conversation from all later turns.
    let text_from = |at| std::str::from_utf8(raw.get(at..)?).ok();
    let Parsed { body, lead, .. } = bookmark::parse(&raw, text_from, &session, "http")?;
    Some((
        body,
        lead.map(|lead| Prefix {
            raw: raw.clone(),
            lead,
        }),
    ))
}
