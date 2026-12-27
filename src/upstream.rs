use crate::config::{ProviderAuthConfig, ProviderAuthType, ProviderConfig};
use crate::error::{AppError, ForwardedHeaders, error_chain};
use crate::payload::JsonKind;
use serde_json::Value;

mod error;
pub(crate) mod reader;

use error::transport_error;
pub(crate) use error::{
    FailureResponse, UpstreamErrorFields, extract_error_members, non_success_upstream_error,
    read_http_error_body, reported_error_object,
};
pub use error::{UpstreamCallError, UpstreamErrorInfo, UpstreamErrorKind, UpstreamErrorSource};

struct ByteCounter(usize);
impl std::io::Write for ByteCounter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0 = self.0.saturating_add(buf.len());
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Length of the encoded string contents, excluding the surrounding quotes.
pub(crate) fn escaped_len(text: &str) -> usize {
    let mut count = ByteCounter(0);
    crate::payload::write_escaped(&mut count, text.as_bytes()).expect("infallible byte counter");
    count.0
}

/// Byte length of `value` serialized as compact JSON, computed without
/// allocating the serialized text.
pub fn serialized_json_len(value: &Value) -> usize {
    counted_json_len(value).expect("serializing a JSON value into an infallible writer cannot fail")
}

pub(crate) fn counted_json_len(
    value: &(impl serde::Serialize + ?Sized),
) -> serde_json::Result<usize> {
    let mut counter = ByteCounter(0);
    serde_json::to_writer(&mut counter, value)?;
    Ok(counter.0)
}

/// Bounded concurrent upload semaphore reserved strictly for giant disk-spooled
/// JSON bodies (`body.large.is_some()`). In-memory bodies pass `Bytes` directly
/// to `reqwest` without cross-provider head-of-line queuing.
const MAX_CONCURRENT_SPOOLED_UPLOADS: usize = 32;

static SPOOLED_UPLOAD_SEMAPHORE: std::sync::LazyLock<std::sync::Arc<tokio::sync::Semaphore>> =
    std::sync::LazyLock::new(|| {
        std::sync::Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_SPOOLED_UPLOADS))
    });

fn estimate_json_size(value: &Value) -> usize {
    match value {
        Value::Null => 4,
        Value::Bool(b) => {
            if *b {
                4
            } else {
                5
            }
        }
        Value::Number(_) => 16,
        Value::String(s) => s.len().saturating_add(2),
        Value::Array(items) => items.iter().fold(2usize, |acc, item| {
            acc.saturating_add(estimate_json_size(item))
                .saturating_add(1)
        }),
        Value::Object(map) => map.iter().fold(2usize, |acc, (k, v)| {
            acc.saturating_add(k.len())
                .saturating_add(4)
                .saturating_add(estimate_json_size(v))
        }),
    }
}

fn serialize_value_compact(value: &Value) -> Vec<u8> {
    let est = estimate_json_size(value);
    let cap = est
        .saturating_add((est >> 6).min(64 * 1024))
        .saturating_add(64);
    let mut buf = Vec::with_capacity(cap);
    crate::payload::write_json(&mut buf, value, None)
        .expect("serializing a JSON value into memory cannot fail");
    if buf.capacity().saturating_sub(buf.len()) > 64 * 1024 {
        buf.shrink_to_fit();
    }
    buf
}

/// An upstream JSON request body serialized once (FP6j-2). The bytes equal
/// `serde_json::to_vec` of the source value, so the caller can drop that value
/// before awaiting the upstream response.
pub struct JsonBody {
    bytes: Vec<u8>,
    large: Option<Value>,
    estimated_bytes: usize,
    /// What the upstream answers to it.
    answer: JsonKind,
}

impl JsonBody {
    pub fn new(value: &Value) -> Self {
        if crate::payload::contains_large(value) {
            let estimated_bytes = crate::payload::expanded_json_len(value);
            return Self {
                bytes: Vec::new(),
                large: Some(value.clone()),
                estimated_bytes,
                answer: JsonKind::Response,
            };
        }
        let bytes = serialize_value_compact(value);
        let estimated_bytes = bytes.len();
        Self {
            bytes,
            large: None,
            estimated_bytes,
            answer: JsonKind::Response,
        }
    }

    /// Consumes `value` directly so spooled large bodies never deep-clone the
    /// JSON tree before streaming.
    pub fn from_value(value: Value) -> Self {
        if crate::payload::contains_large(&value) {
            let estimated_bytes = crate::payload::expanded_json_len(&value);
            return Self {
                bytes: Vec::new(),
                large: Some(value),
                estimated_bytes,
                answer: JsonKind::Response,
            };
        }
        let bytes = serialize_value_compact(&value);
        let estimated_bytes = bytes.len();
        Self {
            bytes,
            large: None,
            estimated_bytes,
            answer: JsonKind::Response,
        }
    }

    pub(crate) fn expecting(self, answer: JsonKind) -> Self {
        Self { answer, ..self }
    }

    fn is_spooled(&self) -> bool {
        self.large.is_some()
    }

    pub fn byte_len(&self) -> usize {
        self.estimated_bytes
    }

    /// UTF-8 text of the body, for transports that send text frames.
    pub fn into_string(self) -> String {
        String::from_utf8(self.bytes).expect("serde_json always writes UTF-8")
    }
}

/// Connection options can make otherwise end-to-end fields hop-by-hop.
pub(crate) fn connection_nominates(headers: &reqwest::header::HeaderMap, name: &str) -> bool {
    headers
        .get_all(reqwest::header::CONNECTION)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .any(|option| option.trim().eq_ignore_ascii_case(name))
}

pub(crate) fn passthrough_pattern(key: &str) -> Option<&str> {
    let (prefix, pattern) = key.split_once(':')?;
    (prefix.eq_ignore_ascii_case("re") || prefix.eq_ignore_ascii_case("regex"))
        .then(|| pattern.trim())
}

pub(crate) fn compile_passthrough_regex(pattern: &str) -> Result<regex::Regex, regex::Error> {
    regex::RegexBuilder::new(pattern)
        .case_insensitive(true)
        .size_limit(64 * 1024)
        .dfa_size_limit(64 * 1024)
        .build()
}

/// Parse the part following `{client_header:`. A fallback can contain its own
/// placeholders, so its closing brace isn't necessarily the first one.
pub(crate) fn client_header_parts(input: &str) -> Option<(&str, Option<&str>, &str)> {
    let split = input.find(['|', '}'])?;
    let name = input[..split].trim();
    let rest = &input[split + 1..];
    if input.as_bytes()[split] == b'}' {
        return Some((name, None, rest));
    }
    let mut depth = 0;
    for (index, brace) in rest.match_indices(['{', '}']) {
        match brace {
            "{" => depth += 1,
            _ if depth == 0 => return Some((name, Some(&rest[..index]), &rest[index + 1..])),
            _ => depth -= 1,
        }
    }
    None
}

pub(crate) fn is_auth_header(name: &str) -> bool {
    [
        "authorization",
        "x-api-key",
        "x-goog-api-key",
        "api-key",
        "proxy-authorization",
    ]
    .iter()
    .any(|key| name.eq_ignore_ascii_case(key))
}

/// These defaults are attached after the routing layer resolves extra headers.
pub(crate) fn has_transport_default(name: &str) -> bool {
    is_auth_header(name)
        || name.eq_ignore_ascii_case("content-type")
        || name.eq_ignore_ascii_case("user-agent")
        || name.eq_ignore_ascii_case("accept")
}

fn valid_request_id(id: &[u8]) -> bool {
    (5..=256).contains(&id.len())
        && id.starts_with(b"req_")
        && id
            .iter()
            .all(|&c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

/// Select retry, rate-limit and native protocol metadata. The attempt driver
/// limits translated errors to Retry-After and drops translated success headers.
pub fn forwarded_response_headers(headers: &reqwest::header::HeaderMap) -> ForwardedHeaders {
    headers
        .iter()
        .filter(|(name, value)| {
            let name = name.as_str();
            let allowed = match name {
                "request-id" | "x-request-id" => {
                    valid_request_id(value.as_bytes())
                        && headers.get_all(name).iter().nth(1).is_none()
                }
                "retry-after"
                | "retry-after-ms"
                | "x-should-retry"
                | "x-generation-id"
                | "anthropic-cache-keepalive"
                | "anthropic-thinking-prefix-mismatch"
                | "x-cc-thread-turn"
                | "x-cc-tender-quilt"
                | "x-claude-code-route-final-answer"
                | "openai-model"
                | "openai-processing-ms"
                | "openai-version"
                | "x-models-etag"
                | "x-reasoning-included"
                | "x-codex-turn-state"
                | "x-codex-websocket-max-message-bytes"
                | "x-codex-promo-message"
                | "x-codex-rate-limit-reached-type"
                | "x-codex-safety-buffering-enabled"
                | "x-codex-safety-buffering-faster-model" => true,
                _ => {
                    name.starts_with("anthropic-ratelimit-")
                        || name.starts_with("x-ratelimit-")
                        || is_account_header(name)
                }
            };
            allowed && !connection_nominates(headers, name)
        })
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

/// Identity, credit and quota-window headers of the upstream account. The
/// account belongs to the operator, so `mask_sensitive_info` keeps them from clients.
pub(crate) fn is_account_header(name: &str) -> bool {
    matches!(
        name,
        "anthropic-organization-id" | "anthropic-workspace-id" | "openai-organization"
    ) || name.starts_with("x-codex-credits-")
        || (name.starts_with("x-codex-")
            && [
                "-limit-name",
                "-used-percent",
                "-reset-at",
                "-window-minutes",
            ]
            .iter()
            .any(|suffix| name.ends_with(suffix)))
}

pub(crate) type JsonResponse = (Value, ForwardedHeaders, FailureResponse);

/// Sends JSON and returns the decoded 2xx body with its HTTP metadata.
/// CFG-6a item 1: the deadline includes upload and the entire response.
pub(crate) async fn call_upstream_json_with_response_headers(
    client: &reqwest::Client,
    provider: &ProviderConfig,
    auth_value: &str,
    path: &str,
    body: JsonBody,
    timeout_ms: u64,
    extra_headers: &[(String, String)],
) -> Result<JsonResponse, UpstreamCallError> {
    let answer = body.answer;
    with_deadline(timeout_ms, "upstream response not completed", async {
        let req = if body.is_spooled() {
            let permit = SPOOLED_UPLOAD_SEMAPHORE
                .clone()
                .acquire_owned()
                .await
                .expect("upload semaphore is never closed");
            json_request_with_permit(
                client,
                provider,
                auth_value,
                path,
                body,
                extra_headers,
                permit,
            )?
        } else {
            json_request(client, provider, auth_value, path, body, extra_headers)?
        };
        exchange_json(req, answer).await
    })
    .await
}

async fn exchange_json(
    req: reqwest::RequestBuilder,
    kind: JsonKind,
) -> Result<JsonResponse, UpstreamCallError> {
    let resp = exchange(req).await?;
    let forwarded = forwarded_response_headers(resp.headers());
    let failure_response = FailureResponse::from_http(&resp);
    match read_json_body(resp, kind).await {
        Ok(value) => Ok((value, forwarded, failure_response)),
        Err(mut err) => {
            err.set_forwarded_headers(forwarded);
            Err(err)
        }
    }
}

/// Sends a JSON request and returns the 2xx response with its body unread.
/// CFG-6a item 2: `timeout_ms` bounds only the response headers (and a
/// non-2xx error body); the caller bounds the 2xx body by idle time.
pub async fn call_upstream_raw_with_timeout_and_headers(
    client: &reqwest::Client,
    provider: &ProviderConfig,
    auth_value: &str,
    path: &str,
    body: JsonBody,
    timeout_ms: u64,
    extra_headers: &[(String, String)],
) -> Result<reqwest::Response, UpstreamCallError> {
    if !body.is_spooled() {
        let req = json_request(client, provider, auth_value, path, body, extra_headers)?;
        return with_deadline(
            timeout_ms,
            "upstream response headers not received",
            exchange(req),
        )
        .await;
    }
    with_deadline(
        timeout_ms,
        "upstream response headers not received",
        async {
            let permit = SPOOLED_UPLOAD_SEMAPHORE
                .clone()
                .acquire_owned()
                .await
                .expect("upload semaphore is never closed");
            let req = json_request_with_permit(
                client,
                provider,
                auth_value,
                path,
                body,
                extra_headers,
                permit,
            )?;
            exchange(req).await
        },
    )
    .await
}

/// Multipart counterpart of `call_upstream_json_with_response_headers`.
pub(crate) async fn call_upstream_multipart_json_with_timeout_and_headers(
    client: &reqwest::Client,
    provider: &ProviderConfig,
    auth_value: &str,
    path: &str,
    form: reqwest::multipart::Form,
    timeout_ms: u64,
    extra_headers: &[(String, String)],
) -> Result<JsonResponse, UpstreamCallError> {
    let req = multipart_request(client, provider, auth_value, path, form, extra_headers)?;
    with_deadline(
        timeout_ms,
        "upstream response not completed",
        exchange_json(req, JsonKind::Response),
    )
    .await
}

/// Multipart counterpart of `call_upstream_raw_with_timeout_and_headers`.
pub async fn call_upstream_multipart_with_timeout_and_headers(
    client: &reqwest::Client,
    provider: &ProviderConfig,
    auth_value: &str,
    path: &str,
    form: reqwest::multipart::Form,
    timeout_ms: u64,
    extra_headers: &[(String, String)],
) -> Result<reqwest::Response, UpstreamCallError> {
    let req = multipart_request(client, provider, auth_value, path, form, extra_headers)?;
    with_deadline(
        timeout_ms,
        "upstream response headers not received",
        exchange(req),
    )
    .await
}

pub(crate) fn json_request(
    client: &reqwest::Client,
    provider: &ProviderConfig,
    auth_value: &str,
    path: &str,
    body: JsonBody,
    extra_headers: &[(String, String)],
) -> Result<reqwest::RequestBuilder, UpstreamCallError> {
    // Same header and bytes that `RequestBuilder::json` sets on a fresh request.
    let req = client
        .post(upstream_url(provider, path)?)
        .header(reqwest::header::CONTENT_TYPE, "application/json");
    let req = match body.large {
        Some(value) => req.body(reqwest::Body::wrap_stream(crate::payload::json_stream(
            value,
        ))),
        None => req.body(body.bytes),
    };
    authorize(req, provider, auth_value, extra_headers)
}

fn json_request_with_permit(
    client: &reqwest::Client,
    provider: &ProviderConfig,
    auth_value: &str,
    path: &str,
    body: JsonBody,
    extra_headers: &[(String, String)],
    permit: tokio::sync::OwnedSemaphorePermit,
) -> Result<reqwest::RequestBuilder, UpstreamCallError> {
    let req = client
        .post(upstream_url(provider, path)?)
        .header(reqwest::header::CONTENT_TYPE, "application/json");
    let req = match body.large {
        Some(value) => {
            use futures_util::StreamExt as _;
            let inner = Box::pin(crate::payload::json_stream(value));
            let stream = futures_util::stream::unfold(
                (inner, Some(permit)),
                |(mut inner, mut permit)| async move {
                    match inner.next().await {
                        Some(item) => Some((item, (inner, permit))),
                        None => {
                            drop(permit.take());
                            None
                        }
                    }
                },
            );
            req.body(reqwest::Body::wrap_stream(stream))
        }
        None => {
            drop(permit);
            req.body(bytes::Bytes::from(body.bytes))
        }
    };
    authorize(req, provider, auth_value, extra_headers)
}

fn multipart_request(
    client: &reqwest::Client,
    provider: &ProviderConfig,
    auth_value: &str,
    path: &str,
    form: reqwest::multipart::Form,
    extra_headers: &[(String, String)],
) -> Result<reqwest::RequestBuilder, UpstreamCallError> {
    let req = client.post(upstream_url(provider, path)?).multipart(form);
    authorize(req, provider, auth_value, extra_headers)
}

fn upstream_url(provider: &ProviderConfig, path: &str) -> Result<String, UpstreamCallError> {
    let base = provider.base_url.as_ref().ok_or_else(|| {
        UpstreamCallError::new(
            UpstreamErrorKind::Http,
            None,
            "missing base_url".to_string(),
        )
    })?;
    Ok(join_url(base, path))
}

pub(crate) fn authorize(
    req: reqwest::RequestBuilder,
    provider: &ProviderConfig,
    auth_value: &str,
    extra_headers: &[(String, String)],
) -> Result<reqwest::RequestBuilder, UpstreamCallError> {
    let auth = provider.auth.as_ref().ok_or_else(|| {
        UpstreamCallError::new(UpstreamErrorKind::Http, None, "missing auth".to_string())
    })?;
    let req = apply_auth(req, auth, auth_value).map_err(|err| {
        UpstreamCallError::new(UpstreamErrorKind::Http, None, err.into_inner().message)
    })?;
    if extra_headers.is_empty() {
        return Ok(req);
    }
    let (client, request) = req.build_split();
    let mut request = request.map_err(|err| transport_error(None, &err))?;
    let overrides = request.headers_mut();
    for (k, v) in extra_headers {
        let name = reqwest::header::HeaderName::from_bytes(k.as_bytes()).map_err(|err| {
            UpstreamCallError::new(UpstreamErrorKind::Http, None, err.to_string())
        })?;
        // Reqwest injects missing Accept and User-Agent at send time. An empty
        // value clears those client defaults; request-level defaults can be removed.
        if v.is_empty() && (is_auth_header(k) || name == reqwest::header::CONTENT_TYPE) {
            overrides.remove(name);
            continue;
        }
        // HTTP fallback must not advertise a WebSocket handshake version.
        let features;
        let value = if name == "openai-beta" && v.contains("responses_websockets=") {
            features = v
                .split(',')
                .map(str::trim)
                .filter(|token| !token.is_empty() && !token.starts_with("responses_websockets="))
                .collect::<Vec<_>>()
                .join(",");
            if features.is_empty() {
                overrides.remove(name);
                continue;
            }
            &features
        } else {
            v
        };
        let mut value = reqwest::header::HeaderValue::from_str(value).map_err(|err| {
            UpstreamCallError::new(UpstreamErrorKind::Http, None, err.to_string())
        })?;
        value.set_sensitive(is_auth_header(k));
        overrides.insert(name, value);
    }
    Ok(reqwest::RequestBuilder::from_parts(client, request))
}

/// Sends `req` and returns the response when its status is 2xx.
async fn exchange(req: reqwest::RequestBuilder) -> Result<reqwest::Response, UpstreamCallError> {
    let resp = send_request(req).await?;
    let status = resp.status();
    if !status.is_success() {
        return Err(non_success_upstream_error(resp, status).await);
    }
    Ok(resp)
}

pub(crate) async fn send_request(
    req: reqwest::RequestBuilder,
) -> Result<reqwest::Response, UpstreamCallError> {
    req.send().await.map_err(|err| transport_error(None, &err))
}

pub(crate) async fn read_json_body(
    resp: reqwest::Response,
    kind: JsonKind,
) -> Result<Value, UpstreamCallError> {
    let status = resp.status();
    if let Some(payload) = crate::payload::current() {
        use futures_util::TryStreamExt as _;
        let stream = resp
            .bytes_stream()
            .map_err(|error| crate::payload::ReadError::Transport(error_chain(&error)));
        return crate::payload::read_json(stream, payload, crate::payload::WIRE_LIMIT, kind)
            .await
            .map_err(|error| {
                let kind = match error {
                    crate::payload::ReadError::Transport(_) => UpstreamErrorKind::Network,
                    _ => UpstreamErrorKind::Http,
                };
                UpstreamCallError::new(kind, Some(status), error.to_string())
            });
    }
    let bytes = crate::bounded_response::read_response_body_with_limit(resp, 50 * 1024 * 1024)
        .await
        .map_err(|error| {
            UpstreamCallError::new(UpstreamErrorKind::Network, Some(status), error.to_string())
        })?;
    serde_json::from_slice(&bytes).map_err(|err| {
        UpstreamCallError::new(UpstreamErrorKind::Http, Some(status), err.to_string())
    })
}

/// CFG-6a item 4: an expired deadline is a transport failure.
async fn with_deadline<T>(
    timeout_ms: u64,
    what: &str,
    call: impl Future<Output = Result<T, UpstreamCallError>>,
) -> Result<T, UpstreamCallError> {
    tokio::time::timeout(std::time::Duration::from_millis(timeout_ms), call)
        .await
        .unwrap_or_else(|_| {
            Err(UpstreamCallError::new(
                UpstreamErrorKind::Network,
                None,
                format!("{what} within {timeout_ms}ms"),
            ))
        })
}

fn apply_auth(
    req: reqwest::RequestBuilder,
    auth: &ProviderAuthConfig,
    auth_value: &str,
) -> Result<reqwest::RequestBuilder, AppError> {
    match auth.auth_type {
        ProviderAuthType::Bearer => Ok(req.bearer_auth(auth_value)),
        ProviderAuthType::Header => {
            let header_name = auth
                .header_name
                .clone()
                .unwrap_or_else(|| "x-api-key".to_string());
            let req = req.header(header_name.as_str(), auth_value);
            // Official Anthropic authenticates `x-api-key`. Many Messages-compatible
            // relays authenticate Bearer. Send both when the header is `x-api-key`.
            if header_name.eq_ignore_ascii_case("x-api-key") {
                Ok(req.bearer_auth(auth_value))
            } else {
                Ok(req)
            }
        }
        ProviderAuthType::Query => {
            let query_name = auth
                .query_name
                .clone()
                .unwrap_or_else(|| "api_key".to_string());
            Ok(req.query(&[(query_name, auth_value)]))
        }
    }
}

fn is_api_version(segment: &str) -> bool {
    let Some(version) = segment.strip_prefix('v') else {
        return false;
    };
    let digits = version
        .strip_suffix("alpha")
        .or_else(|| version.strip_suffix("beta"))
        .unwrap_or(version);
    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
}

fn base_path_has_api_version(base_path: &str) -> bool {
    if base_path.ends_with("/backend-api/codex") {
        return true;
    }
    let mut segments = base_path.rsplit('/').filter(|segment| !segment.is_empty());
    let Some(last) = segments.next() else {
        return false;
    };
    if is_api_version(last) {
        return true;
    }
    // Gemini's OpenAI-compatible root ends with `/<version>/openai` and omits `/v1`.
    last == "openai" && segments.next().is_some_and(is_api_version)
}

fn split_query(url: &str) -> (&str, &str) {
    let url = url.split_once('#').map_or(url, |(url, _)| url);
    url.split_once('?').unwrap_or((url, ""))
}

pub(crate) fn join_url(base: &str, path: &str) -> String {
    let (base, base_query) = split_query(base);
    let (path, path_query) = split_query(path);
    let base = base.trim_end_matches('/');
    let mut path = path.trim_start_matches('/');
    let base_path = base.split_once("://").map_or(base, |(_, authority)| {
        authority.find('/').map_or("", |start| &authority[start..])
    });
    // The official Codex backend is a complete API root. Dialect alone is not
    // enough: root-domain Codex relays still serve /v1/responses.
    if base_path_has_api_version(base_path) {
        let (first, rest) = path.split_once('/').unwrap_or((path, ""));
        if matches!(first, "v1" | "v1beta" | "v1alpha") {
            path = rest;
        }
    }
    let mut url =
        String::with_capacity(base.len() + path.len() + base_query.len() + path_query.len() + 3);
    url.push_str(base);
    if !path.is_empty() {
        url.push('/');
        url.push_str(path);
    }
    if !base_query.is_empty() {
        url.push('?');
        url.push_str(base_query);
    }
    if !path_query.is_empty() {
        url.push(if base_query.is_empty() { '?' } else { '&' });
        url.push_str(path_query);
    }
    url
}

#[cfg(test)]
mod header_override_tests {
    use super::*;

    #[test]
    fn replaces_both_messages_credentials_and_strips_ws_features() {
        let provider = ProviderConfig {
            id: "test".into(),
            provider_type: crate::config::ProviderType::Messages,
            base_url: Some("https://example.com".into()),
            auth: Some(ProviderAuthConfig {
                auth_type: ProviderAuthType::Header,
                header_name: Some("x-api-key".into()),
                query_name: None,
                value: String::new(),
            }),
        };
        crate::upstream_websocket::ensure_rustls_crypto_provider();
        let client = reqwest::Client::new();
        let request = json_request(
            &client,
            &provider,
            "original",
            "/v1/messages",
            JsonBody::new(&Value::Null),
            &[
                ("AUTHORIZATION".into(), "custom".into()),
                ("X-Api-Key".into(), String::new()),
                ("Content-Type".into(), "application/custom".into()),
                (
                    "OpenAI-Beta".into(),
                    "one,responses_websockets=two,three".into(),
                ),
            ],
        )
        .unwrap()
        .build()
        .unwrap();
        let headers = request.headers();
        assert_eq!(headers.get_all("authorization").iter().count(), 1);
        assert_eq!(headers["authorization"], "custom");
        assert!(!headers.contains_key("x-api-key"));
        assert_eq!(headers["content-type"], "application/custom");
        assert_eq!(headers["openai-beta"], "one,three");
    }
}
