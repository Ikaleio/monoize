//! Full catalogs for discovery. Native Gemini requests keep their own pagination.
use crate::bounded_response::{read_response_body_with_limit, upstream_discovery_max_bytes};
use crate::error::{AppError, AppResult};
use axum::http::{HeaderMap, StatusCode};
use reqwest::{RequestBuilder, Response};
use serde_json::Value;
use std::collections::HashSet;
use std::time::Duration;

pub(crate) enum Catalog {
    Complete(HeaderMap, Value),
    Upstream(Response),
}

fn failed(message: &'static str) -> AppError {
    AppError::new(StatusCode::BAD_GATEWAY, "upstream_fetch_failed", message)
}

/// Keep the original credential, proxy and query across pages. A later upstream
/// failure must reach the caller instead of making a partial list look complete.
pub(crate) async fn fetch(request: RequestBuilder, timeout: Duration) -> AppResult<Catalog> {
    tokio::time::timeout(timeout, collect(request))
        .await
        .map_err(|_| failed("Gemini model discovery timed out"))?
}

async fn collect(request: RequestBuilder) -> AppResult<Catalog> {
    let mut remaining = upstream_discovery_max_bytes();
    let mut cursors = HashSet::new();
    let mut names = HashSet::new();
    let mut models = Vec::new();
    let mut first = None;
    let mut next = None;
    loop {
        let mut page = request
            .try_clone()
            .ok_or_else(|| failed("invalid model list request"))?;
        if let Some(token) = next.take() {
            page = page.query(&[("pageToken", token)]);
        }
        let response = page
            .send()
            .await
            .map_err(|_| failed("could not fetch Gemini model list"))?;
        if response.status() != StatusCode::OK {
            return Ok(Catalog::Upstream(response));
        }
        let headers = response.headers().clone();
        let body = read_response_body_with_limit(response, remaining)
            .await
            .map_err(|e| {
                if e.is_limit_exceeded() {
                    AppError::new(
                        StatusCode::BAD_GATEWAY,
                        "upstream_discovery_response_too_large",
                        e.to_string(),
                    )
                } else {
                    failed("could not read Gemini model list")
                }
            })?;
        remaining -= body.len();
        let invalid = || failed("invalid Gemini model list");
        let mut list: serde_json::Map<String, Value> =
            serde_json::from_slice(&body).map_err(|_| invalid())?;
        match list.remove("models") {
            Some(Value::Array(page)) => {
                for model in page {
                    let name = model
                        .get("name")
                        .and_then(Value::as_str)
                        .ok_or_else(invalid)?;
                    if names.insert(name.strip_prefix("models/").unwrap_or(name).to_owned()) {
                        models.push(model);
                    }
                }
            }
            None if !list.contains_key("error") => {}
            _ => return Err(invalid()),
        }
        let token = list.remove("nextPageToken");
        let (headers, metadata) = first.get_or_insert((headers, list));
        match token {
            Some(Value::String(token)) if !token.is_empty() => {
                if !cursors.insert(token.clone()) {
                    return Err(failed("repeated Gemini model list page token"));
                }
                next = Some(token);
            }
            None | Some(Value::Null | Value::String(_)) => {
                metadata.insert("models".into(), Value::Array(models));
                return Ok(Catalog::Complete(
                    std::mem::take(headers),
                    Value::Object(std::mem::take(metadata)),
                ));
            }
            _ => return Err(invalid()),
        }
    }
}
