use crate::handlers::DownstreamProtocol;
use crate::urp::ApiError;
use axum::extract::rejection::JsonRejection;
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value};
use std::ops::{Deref, DerefMut};

const CREDENTIAL_ERROR_SIGNALS: [&str; 4] = [
    "authentication_error",
    "invalid_api_key",
    "permission_error",
    "permission_denied",
];

/// SE2a: the class signals of one upstream error. Every SE2a status and credential derivation
/// reads them.
#[derive(Clone, Copy, Default)]
pub(crate) struct StreamErrorDetails<'a> {
    pub(crate) code: Option<&'a str>,
    pub(crate) error_type: Option<&'a str>,
    pub(crate) explicit_status: Option<StatusCode>,
}

impl<'a> StreamErrorDetails<'a> {
    pub(crate) fn of(error: &'a ApiError) -> Self {
        let filled = |value: &'a Option<String>| value.as_deref().filter(|value| !value.is_empty());
        Self {
            code: filled(&error.code),
            error_type: filled(&error.class),
            explicit_status: error
                .status
                .filter(|status| (400..=599).contains(status))
                .and_then(|status| StatusCode::from_u16(status).ok()),
        }
    }

    fn signal(self, expected: &[&str]) -> bool {
        self.code.is_some_and(|code| expected.contains(&code))
            || self
                .error_type
                .is_some_and(|value| expected.contains(&value))
    }

    pub(crate) fn is_credential_failure(self) -> bool {
        self.explicit_status
            .is_some_and(|status| matches!(status.as_u16(), 401 | 403 | 407))
            || self.signal(&CREDENTIAL_ERROR_SIGNALS)
    }

    /// The status that a well-known rate-limit or server-error code or type implies.
    pub(crate) fn implied_status(self) -> Option<StatusCode> {
        if self.signal(&["rate_limit_exceeded", "rate_limit_error"]) {
            Some(StatusCode::TOO_MANY_REQUESTS)
        } else if self.signal(&["server_error", "api_error", "overloaded_error"]) {
            Some(StatusCode::INTERNAL_SERVER_ERROR)
        } else {
            None
        }
    }

    /// SE2a: the explicit status, else the implied status, else 502.
    pub(crate) fn status(self) -> StatusCode {
        self.explicit_status
            .or_else(|| self.implied_status())
            .unwrap_or(StatusCode::BAD_GATEWAY)
    }
}

/// SE1d `FWD`: allowlisted upstream response metadata.
pub type ForwardedHeaders = Vec<(HeaderName, HeaderValue)>;

/// Copies `FWD` headers onto a downstream response.
pub fn append_forwarded_headers(response: &mut Response, headers: ForwardedHeaders) {
    for (name, value) in headers {
        response.headers_mut().append(name, value);
    }
}

/// SE1d `FWD` of an error frame that carries its HTTP headers in the body. A value is text, a
/// number, or a list of texts.
pub(crate) fn forwarded_error_headers(members: &Map<String, Value>) -> ForwardedHeaders {
    let mut headers = reqwest::header::HeaderMap::new();
    for (name, value) in members {
        let Ok(name) = HeaderName::from_bytes(name.as_bytes()) else {
            continue;
        };
        let values = match value {
            Value::Array(values) => values.as_slice(),
            value => std::slice::from_ref(value),
        };
        for value in values {
            let value = match value {
                Value::String(text) => HeaderValue::from_str(text).ok(),
                Value::Number(number) => HeaderValue::from_str(&number.to_string()).ok(),
                _ => None,
            };
            if let Some(value) = value {
                headers.append(&name, value);
            }
        }
    }
    if headers.is_empty() {
        return Vec::new();
    }
    crate::upstream::forwarded_response_headers(&headers)
}

#[derive(Clone)]
pub struct AppError(Box<AppErrorBody>);

#[derive(Clone)]
pub struct AppErrorBody {
    pub status: StatusCode,
    pub code: String,
    pub message: String,
    pub error_type: String,
    pub param: Option<String>,
    pub upstream_status: Option<u16>,
    pub upstream_code: Option<String>,
    pub upstream_type: Option<String>,
    pub upstream_param: Option<String>,
    pub(crate) retry_after_seconds: Option<u16>,
    pub(crate) reported_error: crate::upstream::UpstreamErrorFields,
    pub(crate) actual_upstream_status: Option<u16>,
    pub(crate) target_capability: bool,
    /// When set, request logs use this instead of `message` so the client
    /// receives sanitized text while internal logs retain full detail.
    pub internal_message: Option<String>,
    /// The downstream encoder already sent its complete terminal error sequence.
    pub downstream_stream_terminal_sent: bool,
    /// SE1d: headers copied onto the downstream error response.
    pub forwarded_headers: ForwardedHeaders,
    /// What the upstream said, as the client may see it. A client of the same protocol gets all of it.
    pub(crate) reported: Option<Box<ApiError>>,
    /// RTA-8b: original status and code of a masked Channel credential failure.
    pub credential_failure: Option<CredentialFailure>,
}

impl std::fmt::Debug for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppError")
            .field("status", &self.status)
            .field("code", &self.code)
            .field("message", &self.message)
            .field("error_type", &self.error_type)
            .field("param", &self.param)
            .field("upstream_status", &self.upstream_status)
            .field("upstream_code", &self.upstream_code)
            .field("upstream_type", &self.upstream_type)
            .field("upstream_param", &self.upstream_param)
            .field("internal_message", &self.internal_message)
            .field(
                "downstream_stream_terminal_sent",
                &self.downstream_stream_terminal_sent,
            )
            .field("forwarded_headers", &self.forwarded_headers)
            .field("credential_failure", &self.credential_failure)
            .finish()
    }
}

impl Deref for AppError {
    type Target = AppErrorBody;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for AppError {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

/// RTA-8b body diagnostics. Kept apart from `upstream_status` and
/// `upstream_code` because those drive the client-visible status and code on
/// every rendering path, including WebSocket error frames.
#[derive(Debug, Clone)]
pub struct CredentialFailure {
    pub upstream_status: u16,
    pub upstream_code: Option<String>,
}

impl CredentialFailure {
    /// Adds the diagnostics to a rendered error object.
    pub fn insert_into(&self, error: &mut serde_json::Value) {
        let Some(error) = error.as_object_mut() else {
            return;
        };
        error.insert("upstream_status".to_string(), self.upstream_status.into());
        if let Some(code) = &self.upstream_code {
            error.insert("upstream_code".to_string(), code.as_str().into());
        }
    }
}

impl AppError {
    pub fn new(status: StatusCode, code: impl Into<String>, message: impl Into<String>) -> Self {
        Self(Box::new(AppErrorBody {
            status,
            code: code.into(),
            message: message.into(),
            error_type: "invalid_request_error".to_string(),
            param: None,
            upstream_status: None,
            upstream_code: None,
            upstream_type: None,
            upstream_param: None,
            retry_after_seconds: None,
            reported_error: crate::upstream::UpstreamErrorFields::default(),
            actual_upstream_status: None,
            target_capability: false,
            internal_message: None,
            downstream_stream_terminal_sent: false,
            forwarded_headers: Vec::new(),
            reported: None,
            credential_failure: None,
        }))
    }

    pub(crate) fn into_inner(self) -> AppErrorBody {
        *self.0
    }

    pub fn with_internal_message(mut self, msg: impl Into<String>) -> Self {
        self.internal_message = Some(msg.into());
        self
    }

    pub fn with_downstream_stream_terminal_sent(mut self, sent: bool) -> Self {
        self.downstream_stream_terminal_sent = sent;
        self
    }
    pub fn with_type(mut self, error_type: impl Into<String>) -> Self {
        self.error_type = error_type.into();
        self
    }

    pub fn with_param(mut self, param: impl Into<String>) -> Self {
        self.param = Some(param.into());
        self
    }

    pub fn with_upstream_error(
        mut self,
        status: Option<StatusCode>,
        code: Option<String>,
        error_type: Option<String>,
        param: Option<String>,
    ) -> Self {
        self.upstream_status = status.map(|status| status.as_u16());
        self.upstream_code = code;
        self.upstream_type = error_type;
        self.upstream_param = param;
        self
    }
}

impl From<JsonRejection> for AppError {
    fn from(rejection: JsonRejection) -> Self {
        let status = rejection.status();
        let code = match status {
            StatusCode::PAYLOAD_TOO_LARGE => "request_too_large",
            _ => "invalid_json",
        };
        Self::new(status, code, rejection.body_text())
    }
}

impl IntoResponse for AppError {
    /// An error of an endpoint that belongs to no protocol, in the form of OpenAI.
    fn into_response(self) -> Response {
        crate::handlers::error_response(DownstreamProtocol::ChatCompletions, self, None)
    }
}

pub type AppResult<T> = Result<T, AppError>;

/// SAN-D4 `CHAIN`: `error` followed by each distinct `source()` message,
/// joined by `": "`. reqwest and hyper omit the cause from `Display`, so the
/// actionable detail (reset, timeout, TLS failure) lives only in the chain.
pub fn error_chain(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let cause_text = cause.to_string();
        if !text.contains(&cause_text) {
            text.push_str(": ");
            text.push_str(&cause_text);
        }
        source = cause.source();
    }
    text
}

/// SAN-D4 text for an SSE stream error. `EventStreamError` exposes no
/// `source()`, so the transport variant is unwrapped explicitly.
pub fn sse_error_chain(error: &eventsource_stream::EventStreamError<reqwest::Error>) -> String {
    match error {
        eventsource_stream::EventStreamError::Transport(error) => {
            format!("Transport error: {}", error_chain(error))
        }
        other => other.to_string(),
    }
}
