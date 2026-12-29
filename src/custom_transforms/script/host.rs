//! The two ways out of the sandbox: the network and the log.

use monoize_core::ssrf::UntrustedHttpClient;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

pub fn log(script_id: &str, level: &str, message: &str) {
    match level {
        "warn" => tracing::warn!(target: "monoize::custom_transform", script_id, "{message}"),
        "error" => tracing::error!(target: "monoize::custom_transform", script_id, "{message}"),
        _ => tracing::info!(target: "monoize::custom_transform", script_id, "{message}"),
    }
}

/// One blocking HTTP round-trip through the client that keeps scripts out of the private network.
pub fn fetch(
    client: &UntrustedHttpClient,
    request_json: &str,
    deadline: Instant,
    max_bytes: usize,
) -> Result<String, String> {
    let request: Value = serde_json::from_str(request_json)
        .map_err(|error| format!("invalid fetch request: {error}"))?;
    let url = request["url"]
        .as_str()
        .ok_or_else(|| "fetch url must be a string".to_string())?
        .to_string();
    let options = &request["options"];
    if !options.is_object() {
        return Err("fetch options must be an object".to_string());
    }
    let method = match options.get("method").and_then(Value::as_str) {
        None => reqwest::Method::GET,
        Some(raw) => raw
            .to_ascii_uppercase()
            .parse::<reqwest::Method>()
            .map_err(|_| format!("invalid fetch method '{raw}'"))?,
    };
    let remaining = deadline
        .checked_duration_since(Instant::now())
        .filter(|duration| !duration.is_zero())
        .ok_or_else(|| "invocation time budget exhausted before fetch".to_string())?;
    let timeout = match options.get("timeout_ms").and_then(Value::as_u64) {
        Some(ms) if ms > 0 => remaining.min(Duration::from_millis(ms)),
        _ => remaining,
    };

    let mut req_headers = Vec::new();
    if let Some(headers) = options.get("headers").and_then(Value::as_object) {
        req_headers.reserve(headers.len());
        for (name, value) in headers {
            let value = value
                .as_str()
                .ok_or_else(|| format!("fetch header '{name}' must be a string"))?;
            req_headers.push((name.clone(), value.to_owned()));
        }
    }
    let req_body = match options.get("body") {
        Some(body) if !body.is_null() => Some(bytes::Bytes::from(
            body.as_str()
                .ok_or_else(|| "fetch body must be a string".to_string())?
                .to_owned(),
        )),
        _ => None,
    };

    let response = tokio::runtime::Handle::current().block_on(async move {
        let response = client
            .send(monoize_core::ssrf::OutboundRequest {
                method,
                url: &url,
                timeout,
                headers: &req_headers,
                body: req_body,
            })
            .await
            .map_err(|error| format!("fetch failed: {error}"))?;
        let status = response.status().as_u16();
        let mut headers = serde_json::Map::new();
        for (name, value) in response.headers() {
            let value = value
                .to_str()
                .map_err(|_| format!("fetch response header '{name}' is not valid UTF-8"))?;
            let key = name.as_str().to_ascii_lowercase();
            match headers.get_mut(&key) {
                Some(Value::String(existing)) => {
                    existing.push_str(", ");
                    existing.push_str(value);
                }
                _ => {
                    headers.insert(key, Value::String(value.to_string()));
                }
            }
        }
        let mut body = Vec::new();
        let mut stream = response;
        while let Some(chunk) = stream
            .chunk()
            .await
            .map_err(|error| format!("fetch body read failed: {error}"))?
        {
            if body.len() + chunk.len() > max_bytes {
                return Err(format!("fetch response body exceeds {max_bytes} bytes"));
            }
            body.extend_from_slice(&chunk);
        }
        let body = String::from_utf8(body)
            .map_err(|_| "fetch response body is not valid UTF-8".to_string())?;
        Ok::<_, String>(json!({
            "status": status,
            "headers": Value::Object(headers),
            "body": body,
        }))
    })?;

    serde_json::to_string(&response)
        .map_err(|error| format!("failed to serialize fetch response: {error}"))
}
