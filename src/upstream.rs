use crate::config::{ProviderAuthConfig, ProviderAuthType, ProviderConfig};
use crate::error::{AppError, ForwardedHeaders, error_chain};
use serde_json::Value;

mod error;

pub(crate) use error::{
    FailureResponse, UpstreamErrorFields, extract_error_members, read_http_error_body,
    reported_error_object,
};
pub use error::{UpstreamCallError, UpstreamErrorInfo, UpstreamErrorKind, UpstreamErrorSource};
use error::{non_success_upstream_error, transport_error};

/// Byte length of `value` serialized as compact JSON, computed without
/// allocating the serialized text.
pub fn serialized_json_len(value: &Value) -> usize {
    counted_json_len(value).expect("serializing a JSON value into an infallible writer cannot fail")
}

pub(crate) fn counted_json_len(
    value: &(impl serde::Serialize + ?Sized),
) -> serde_json::Result<usize> {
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
    serde_json::to_writer(&mut buf, value)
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
}

impl JsonBody {
    pub fn new(value: &Value) -> Self {
        if crate::payload::contains_large(value) {
            let estimated_bytes = crate::payload::expanded_json_len(value);
            return Self {
                bytes: Vec::new(),
                large: Some(value.clone()),
                estimated_bytes,
            };
        }
        let bytes = serialize_value_compact(value);
        let estimated_bytes = bytes.len();
        Self {
            bytes,
            large: None,
            estimated_bytes,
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
            };
        }
        let bytes = serialize_value_compact(&value);
        let estimated_bytes = bytes.len();
        Self {
            bytes,
            large: None,
            estimated_bytes,
        }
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

/// SE1d `FWD`: selects the retry and rate-limit headers of an upstream response.
pub fn forwarded_response_headers(headers: &reqwest::header::HeaderMap) -> ForwardedHeaders {
    headers
        .iter()
        .filter(|(name, _)| {
            let name = name.as_str();
            matches!(name, "retry-after" | "retry-after-ms" | "x-should-retry")
                || name.starts_with("anthropic-ratelimit-")
                || name.starts_with("x-ratelimit-")
        })
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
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
        exchange_json(req).await
    })
    .await
}

async fn exchange_json(req: reqwest::RequestBuilder) -> Result<JsonResponse, UpstreamCallError> {
    let resp = exchange(req).await?;
    let forwarded = forwarded_response_headers(resp.headers());
    let failure_response = FailureResponse::from_http(&resp);
    match read_json_body(resp).await {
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
        exchange_json(req),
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

fn authorize(
    req: reqwest::RequestBuilder,
    provider: &ProviderConfig,
    auth_value: &str,
    extra_headers: &[(String, String)],
) -> Result<reqwest::RequestBuilder, UpstreamCallError> {
    let auth = provider.auth.as_ref().ok_or_else(|| {
        UpstreamCallError::new(UpstreamErrorKind::Http, None, "missing auth".to_string())
    })?;
    let mut req = apply_auth(req, auth, auth_value).map_err(|err| {
        UpstreamCallError::new(UpstreamErrorKind::Http, None, err.into_inner().message)
    })?;
    for (k, v) in extra_headers {
        req = req.header(k, v);
    }
    Ok(req)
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

pub(crate) async fn read_json_body(resp: reqwest::Response) -> Result<Value, UpstreamCallError> {
    let status = resp.status();
    if let Some(payload) = crate::payload::current() {
        use futures_util::TryStreamExt as _;
        let stream = resp
            .bytes_stream()
            .map_err(|error| crate::payload::ReadError::Transport(error_chain(&error)));
        return crate::payload::read_json(stream, payload, crate::payload::WIRE_LIMIT)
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

/// API version path segments recognized at the end of a base URL and at the start of a path.
const API_VERSION_SEGMENTS: [&str; 3] = ["v1", "v1beta", "v1alpha"];

pub(crate) fn join_url(base: &str, path: &str) -> String {
    let base = base.trim_end_matches('/');
    let mut path = path.trim_start_matches('/');
    let base_has_version = base
        .rsplit_once('/')
        .is_some_and(|(_, last)| API_VERSION_SEGMENTS.contains(&last));
    if base_has_version {
        // The configured base version wins over the version baked into the path.
        let (first, rest) = path.split_once('/').unwrap_or((path, ""));
        if API_VERSION_SEGMENTS.contains(&first) {
            path = rest;
        }
    }
    if path.is_empty() {
        base.to_string()
    } else {
        format!("{base}/{path}")
    }
}
