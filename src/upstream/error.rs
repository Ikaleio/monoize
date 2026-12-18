use super::forwarded_response_headers;
use crate::error::{AppError, ForwardedHeaders, error_chain};
use axum::http::StatusCode;
use serde_json::Value;

#[derive(Debug, Clone)]
pub enum UpstreamErrorKind {
    Network,
    Http,
}

/// SAN-D3 (`spec/upstream-error-sanitization.spec.md`): classifies where the
/// error `message` text came from, which decides how much of it may be shown
/// to downstream clients.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpstreamErrorSource {
    /// The request could not be sent or its response body could not be read.
    Transport,
    /// Non-2xx upstream response with a parseable `error.message`.
    StructuredBody,
    /// Non-2xx upstream response whose non-empty body had no parseable
    /// `error.message`; `message` carries the raw body for server logs only.
    UnparsedBody,
    /// Non-2xx upstream response with an empty body.
    EmptyBody,
    /// Monoize-generated diagnostic (config, encoding, 2xx decode failures).
    Internal,
}

#[derive(Debug, Clone)]
pub struct UpstreamCallError {
    pub kind: UpstreamErrorKind,
    pub status: Option<StatusCode>,
    pub code: Option<String>,
    pub error_type: Option<String>,
    pub param: Option<String>,
    pub message: String,
    pub source: UpstreamErrorSource,
    pub(crate) reported_error: UpstreamErrorFields,
}

impl UpstreamCallError {
    pub fn new(kind: UpstreamErrorKind, status: Option<StatusCode>, message: String) -> Self {
        // SAN-D3 defaults: network-kind messages are transport diagnostics
        // (reqwest text may embed the upstream URL); HTTP-kind messages built
        // by constructors other than the non-2xx response path are
        // Monoize-generated diagnostics.
        let source = match kind {
            UpstreamErrorKind::Network => UpstreamErrorSource::Transport,
            UpstreamErrorKind::Http => UpstreamErrorSource::Internal,
        };
        Self {
            kind,
            status,
            code: None,
            error_type: None,
            param: None,
            message,
            source,
            reported_error: UpstreamErrorFields::default(),
        }
    }

    pub fn with_error_info(mut self, info: UpstreamErrorInfo) -> Self {
        self.code = info.code;
        self.error_type = info.error_type;
        self.param = info.param;
        self
    }

    pub fn with_source(mut self, source: UpstreamErrorSource) -> Self {
        self.source = source;
        self
    }

    pub(crate) fn failure_response(&self) -> FailureResponse {
        self.reported_error
            .0
            .as_ref()
            .and_then(|reported| reported.response)
            .unwrap_or_else(|| match self.source {
                UpstreamErrorSource::EmptyBody
                | UpstreamErrorSource::UnparsedBody
                | UpstreamErrorSource::StructuredBody => self
                    .status
                    .map(|status| FailureResponse::new(status, None))
                    .unwrap_or_default(),
                _ => FailureResponse::default(),
            })
    }

    pub(crate) fn take_forwarded_headers(&mut self) -> ForwardedHeaders {
        self.reported_error
            .0
            .as_mut()
            .map(|metadata| std::mem::take(&mut metadata.forwarded_headers))
            .unwrap_or_default()
    }

    // Keep documented diagnostics, not an arbitrary upstream error object or
    // its credentials. The same masking policy applies to all free text.
    pub(crate) fn take_messages_error_details(
        &mut self,
        mask_sensitive_info: bool,
    ) -> Option<Value> {
        let mut details = self
            .reported_error
            .0
            .as_mut()?
            .messages_error_details
            .take()?;
        let fields = details.as_object_mut()?;
        let code = fields.get("error_code")?.as_str()?;
        if code.is_empty() || !code.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return None;
        }
        let mask = |value: &mut Value| {
            if let Value::String(text) = value {
                if mask_sensitive_info {
                    *text = crate::error_sanitize::mask_sensitive_text(text);
                }
                true
            } else {
                false
            }
        };
        fields.retain(|key, value| match key.as_str() {
            "error_code" => true,
            "max_side_length_pixels" => value.is_u64(),
            "appeal_url" => mask(value),
            "paths" | "unsupported" => value
                .as_array_mut()
                .is_some_and(|items| items.iter_mut().all(mask)),
            _ => false,
        });
        Some(details)
    }

    pub(super) fn set_forwarded_headers(&mut self, forwarded_headers: ForwardedHeaders) {
        if !forwarded_headers.is_empty() {
            self.reported_error
                .0
                .get_or_insert_with(Box::default)
                .forwarded_headers = forwarded_headers;
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct UpstreamErrorInfo {
    pub code: Option<String>,
    pub error_type: Option<String>,
    pub param: Option<String>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct UpstreamErrorFields(Option<Box<ReportedFailure>>);

#[derive(Debug, Clone, Default)]
// Keep infrequent response detail together so other errors fit inline without allocations.
struct ReportedFailure {
    fields: [Option<String>; 3],
    reported: bool,
    param_is_null: bool,
    response: Option<FailureResponse>,
    forwarded_headers: ForwardedHeaders,
    messages_error_details: Option<Value>,
}

impl UpstreamErrorFields {
    pub(crate) fn from_json(error: &Value) -> Self {
        let mut fields = Self::from_members(|key| error.get(key).and_then(Value::as_str));
        if error.get("param") == Some(&Value::Null) {
            fields.0.get_or_insert_with(Box::default).param_is_null = true;
        }
        fields
    }

    pub(crate) fn has_null_param(&self) -> bool {
        self.0
            .as_ref()
            .is_some_and(|metadata| metadata.param_is_null)
    }

    pub(crate) fn from_members<'a>(member: impl Fn(&str) -> Option<&'a str>) -> Self {
        Self(Some(Box::new(ReportedFailure {
            fields: ["message", "code", "type"].map(|key| member(key).map(str::to_owned)),
            reported: true,
            ..Default::default()
        })))
    }

    pub(crate) fn attach_failure_response(&mut self, response: FailureResponse) {
        self.0.get_or_insert_with(Box::default).response = Some(response);
    }

    pub(crate) fn retry_after_seconds(&self) -> Option<u16> {
        self.0.as_ref()?.response?.retry_after_seconds()
    }

    pub(crate) fn is_reported(&self) -> bool {
        self.0.as_ref().is_some_and(|metadata| metadata.reported)
    }

    pub(crate) fn classify(
        &self,
        rules: &crate::settings::CompiledFailureRules,
        http_status: Option<u16>,
    ) -> Option<crate::settings::RetryableFailureClass> {
        let [message, code, kind] = &self.0.as_ref().filter(|metadata| metadata.reported)?.fields;
        rules.classify(
            http_status,
            [message.as_deref(), code.as_deref(), kind.as_deref()],
        )
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct FailureResponse {
    status: Option<StatusCode>,
    retry_after_seconds: Option<u16>,
}

impl FailureResponse {
    pub(crate) fn from_http(response: &reqwest::Response) -> Self {
        Self::new(
            response.status(),
            parse_retry_after(response.headers(), chrono::Utc::now().timestamp()),
        )
    }

    fn new(status: StatusCode, retry_after_seconds: Option<u16>) -> Self {
        Self {
            status: Some(status),
            retry_after_seconds,
        }
    }

    pub(crate) fn status(self) -> Option<u16> {
        self.status.map(|status| status.as_u16())
    }

    pub(crate) fn retry_after_seconds(self) -> Option<u16> {
        self.retry_after_seconds
    }

    pub(crate) fn apply(self, error: &mut AppError) {
        error.actual_upstream_status = self.status();
        error.retry_after_seconds = self.retry_after_seconds();
    }
}

pub(super) fn transport_error(
    status: Option<StatusCode>,
    err: &reqwest::Error,
) -> UpstreamCallError {
    UpstreamCallError::new(UpstreamErrorKind::Network, status, error_chain(err))
}

/// SAN-D3: classify a non-2xx upstream response. `message` keeps the raw body
/// only when no structured `error.message` exists, so that the routing layer
/// can log it server-side without ever exposing it downstream.
pub(super) async fn non_success_upstream_error(
    resp: reqwest::Response,
    status: StatusCode,
) -> UpstreamCallError {
    let mut forwarded_headers = forwarded_response_headers(resp.headers());
    let allow_body_id = !resp.headers().contains_key("request-id")
        && !super::connection_nominates(resp.headers(), "request-id");
    let retry_after_seconds = parse_retry_after(resp.headers(), chrono::Utc::now().timestamp());
    let (text, _) = read_http_error_body(resp).await;
    let mut parsed = serde_json::from_str::<Value>(&text).ok();
    let mut info = parsed
        .as_ref()
        .map_or_else(UpstreamErrorInfo::default, |value| {
            let mut info = extract_error_members(reported_error_object(value));
            if !value.get("error").is_some_and(Value::is_object) {
                info.message = None;
            }
            info
        });
    let (message, source) = match info.message.take() {
        Some(message) => (message, UpstreamErrorSource::StructuredBody),
        None if text.is_empty() => (
            "upstream returned an empty error body".to_string(),
            UpstreamErrorSource::EmptyBody,
        ),
        None => (text, UpstreamErrorSource::UnparsedBody),
    };
    let mut err = UpstreamCallError::new(UpstreamErrorKind::Http, Some(status), message)
        .with_error_info(info)
        .with_source(source);
    if let Some(value) = parsed.as_mut() {
        err.reported_error = UpstreamErrorFields::from_json(reported_error_object(value));
        if source == UpstreamErrorSource::StructuredBody
            && value.get("type").and_then(Value::as_str) == Some("error")
        {
            // Some native relays supply the request ID only in the envelope.
            // Keep it behind the same validation and family gate as the header.
            if allow_body_id
                && let Some(id) = value.get("request_id").and_then(Value::as_str)
                && super::valid_request_id(id.as_bytes())
                && let Ok(id) = axum::http::HeaderValue::from_str(id)
            {
                forwarded_headers.push((axum::http::HeaderName::from_static("request-id"), id));
            }
            if let Some(details) = value.pointer_mut("/error/details")
                && let Some(reported) = err.reported_error.0.as_mut()
            {
                reported.messages_error_details = Some(details.take());
            }
        }
    }
    if err.reported_error.is_reported() || retry_after_seconds.is_some() {
        err.reported_error
            .attach_failure_response(FailureResponse::new(status, retry_after_seconds));
    }
    err.set_forwarded_headers(forwarded_headers);
    err
}

pub(crate) async fn read_http_error_body(resp: reqwest::Response) -> (String, bool) {
    let mut chunks = resp.bytes_stream();
    use futures_util::StreamExt as _;
    let mut text = Vec::new();
    const ERROR_MAX: usize = 64 * 1024;
    let mut timed_out = false;
    while let Some(result) = chunks.next().await {
        let chunk = match result {
            Ok(chunk) => chunk,
            Err(error) => {
                timed_out = error.is_timeout();
                break;
            }
        };
        let take = chunk.len().min(ERROR_MAX - text.len());
        text.extend_from_slice(&chunk[..take]);
        if text.len() == ERROR_MAX {
            break;
        }
    }
    (String::from_utf8_lossy(&text).into_owned(), timed_out)
}

pub(crate) fn parse_retry_after(headers: &axum::http::HeaderMap, now: i64) -> Option<u16> {
    const MAX_SECONDS: u64 = 3600;

    fn integer(value: &str) -> Option<u64> {
        (!value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| value.parse().unwrap_or(u64::MAX))
    }

    let header = |name: &str| headers.get(name)?.to_str().ok().map(str::trim);
    if let Some(ms) = header("retry-after-ms").and_then(integer) {
        return Some(ms.div_ceil(1000).min(MAX_SECONDS) as u16);
    }
    let value = header("retry-after")?;
    if let Some(seconds) = integer(value) {
        return Some(seconds.min(MAX_SECONDS) as u16);
    }
    let date = parse_http_date(value, now)?;
    Some(
        date.and_utc()
            .timestamp()
            .saturating_sub(now)
            .clamp(0, MAX_SECONDS as i64) as u16,
    )
}

fn parse_http_date(value: &str, now: i64) -> Option<chrono::NaiveDateTime> {
    use chrono::format::{Parsed, StrftimeItems, parse};
    use chrono::{DateTime, Datelike, Months, NaiveDateTime};

    if let Some(date) = ["%a, %d %b %Y %H:%M:%S GMT", "%a %b %e %H:%M:%S %Y"]
        .into_iter()
        .find_map(|format| NaiveDateTime::parse_from_str(value, format).ok())
    {
        return Some(date);
    }

    let mut parsed = Parsed::new();
    parse(
        &mut parsed,
        value,
        StrftimeItems::new("%A, %d-%b-%y %H:%M:%S GMT"),
    )
    .ok()?;
    // RFC 9110 interprets an RFC 850 year more than 50 years ahead as a past year.
    let cutoff = DateTime::from_timestamp(now, 0)?.checked_add_months(Months::new(600))?;
    let suffix = parsed.year_mod_100()?;
    let mut year = cutoff.year() - (cutoff.year() - suffix).rem_euclid(100);
    if year == cutoff.year()
        && (parsed.month()?, parsed.day()?, parsed.to_naive_time().ok()?)
            > (cutoff.month(), cutoff.day(), cutoff.time())
    {
        year -= 100;
    }
    parsed.set_year(i64::from(year)).ok()?;
    parsed.to_naive_datetime_with_offset(0).ok()
}

pub(crate) fn reported_error_object(value: &Value) -> &Value {
    value
        .get("error")
        .filter(|error| error.is_object())
        .unwrap_or(value)
}

pub(crate) fn extract_error_members(error: &Value) -> UpstreamErrorInfo {
    let metadata = error.get("metadata").and_then(Value::as_object);
    UpstreamErrorInfo {
        code: error.get("code").and_then(json_scalar_string).or_else(|| {
            metadata
                .and_then(|metadata| metadata.get("provider_code"))
                .and_then(json_scalar_string)
        }),
        error_type: error.get("type").and_then(json_scalar_string).or_else(|| {
            metadata
                .and_then(|metadata| metadata.get("error_type"))
                .and_then(json_scalar_string)
        }),
        param: error
            .get("param")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        message: error
            .get("message")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
    }
}

fn json_scalar_string(value: &Value) -> Option<String> {
    match value {
        Value::String(value) if !value.is_empty() => Some(value.clone()),
        Value::Number(value) => Some(value.to_string()),
        Value::Bool(value) => Some(value.to_string()),
        _ => None,
    }
}
