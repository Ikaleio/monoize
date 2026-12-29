//! Errors of an upstream: what they mean for routing, and what a client may see of them.

use super::*;
use crate::error::StreamErrorDetails;
use crate::error_sanitize::{mask_sensitive_text, maybe_mask_sensitive_text};
use crate::upstream::{FailureResponse, UpstreamErrorFields};
use crate::urp::{ApiError, Kind};

/// Why an attempt failed, and what follows from it.
#[derive(Debug)]
pub(super) struct Failure {
    pub(super) error: AppError,
    /// What it says about the channel.
    pub(super) class: Option<RetryableFailureClass>,
    /// No other channel gets the request: it could run twice, or nobody can do better.
    pub(super) is_final: bool,
    /// The upstream only makes this answer in one piece.
    pub(super) refuses_stream: bool,
    pub(super) rejects_reasoning: bool,
}

impl Failure {
    /// The next channel may try.
    pub(super) fn new(error: AppError, class: Option<RetryableFailureClass>) -> Self {
        Self {
            error,
            class,
            is_final: false,
            refuses_stream: false,
            rejects_reasoning: false,
        }
    }

    /// The channel cannot take the request, which says nothing about its health.
    pub(super) fn skip(error: AppError) -> Self {
        Self::new(error, None)
    }
}

impl From<AppError> for Failure {
    /// The gateway itself failed. Only a request that the target cannot express has another chance.
    fn from(error: AppError) -> Self {
        Self {
            is_final: !error.target_capability,
            ..Self::skip(error)
        }
    }
}

/// The upstream never answered, or with an HTTP error.
pub(super) fn call_failure(
    error: UpstreamCallError,
    upstream: ProviderType,
    mask: bool,
) -> Failure {
    let refuses_stream = refuses_stream(&error);
    let class = classify_retryable_failure(&error);
    Failure {
        refuses_stream,
        rejects_reasoning: reasoning::refused(&error, upstream),
        ..Failure::new(upstream_error_to_app(error, upstream.wire(), mask), class)
    }
}

/// OpenAI-compatible image providers have no common code for this.
fn refuses_stream(error: &UpstreamCallError) -> bool {
    let status = error.status.map(|status| status.as_u16());
    let class =
        classify_channel_health_failure(status, error.code.as_deref(), error.error_type.as_deref());
    if !matches!(status, Some(400 | 422)) || class == Some(RetryableFailureClass::Persistent) {
        return false;
    }
    if let Some("streaming_not_supported" | "unsupported_streaming") = error.code.as_deref() {
        return true;
    }
    let message = error.message.to_ascii_lowercase();
    let says = |signals: &[&str]| signals.iter().any(|signal| message.contains(signal));
    let about_stream = error.param.as_deref() == Some("stream");
    (about_stream
        && says(&[
            "not support",
            "unsupported",
            "unknown parameter",
            "unrecognized",
        ]))
        || says(&[
            "streaming is not supported",
            "stream is not supported",
            "streaming not supported",
            "does not support streaming",
            "streaming is unsupported",
            "unsupported parameter: 'stream'",
            "unknown parameter: 'stream'",
        ])
}

/// An answer with a success status that only holds an error. A failed response with an id is an
/// answer of its own, except in Chat, which has no such thing.
pub(super) fn hidden_error(upstream: ProviderType, response: &Response) -> Option<ApiError> {
    if response.end.status != Status::Failed {
        return None;
    }
    let is_chat = upstream == ProviderType::ChatCompletion;
    let is_empty = || {
        let mut kinds = response.output.nodes.iter().map(|node| &node.kind);
        response.head.id.is_empty() && kinds.all(|kind| *kind == Kind::Empty)
    };
    (is_chat || is_empty()).then(|| {
        response.end.error.clone().unwrap_or_else(|| ApiError {
            class: Some("server_error".into()),
            code: Some("upstream_error".into()),
            message: Some("the upstream reports that the answer failed".into()),
            ..ApiError::default()
        })
    })
}

/// The upstream reported an error in its own protocol, in a stream or in a response body.
///
/// `upstream_status` stays unset, because a decoder and not an HTTP response named the status, and
/// only the latter says something about every channel behind the same origin.
pub(super) fn reported_failure(error: &ApiError, response: FailureResponse, mask: bool) -> Failure {
    let details = StreamErrorDetails::of(error);
    let status = match details.explicit_status {
        Some(status) => status,
        None if details.is_credential_failure() => StatusCode::UNAUTHORIZED,
        None => details.status(),
    };
    let class = classify_channel_health_failure(
        Some(status.as_u16()),
        error.code.as_deref(),
        error.class.as_deref(),
    );
    let code = error.code.as_deref().unwrap_or("upstream_stream_error");
    let message = error.message.as_deref().unwrap_or("upstream error");
    let mut app = AppError::new(status, code, message).with_upstream_error(
        None,
        error.code.clone(),
        error.class.clone(),
        error.param.clone(),
    );
    app.actual_upstream_status = response.status();
    app.forwarded_headers = crate::error::forwarded_error_headers(&error.headers);
    app.reported_error = UpstreamErrorFields::from_members(|member| match member {
        "message" => error.message.as_deref(),
        "code" => error.code.as_deref(),
        "type" => error.class.as_deref(),
        _ => None,
    });
    app.reported_error.attach_failure_response(response);
    let mut reported = error.clone();
    if mask {
        mask_error(&mut reported);
    }
    app.reported = Some(Box::new(reported));
    Failure::new(app, class)
}

/// The connection broke, went quiet, or ended without an answer.
pub(super) fn broken_stream(mut error: AppError, response: FailureResponse) -> Failure {
    let class = classify_channel_health_failure(
        error.upstream_status,
        error.upstream_code.as_deref(),
        error.upstream_type.as_deref(),
    )
    .or_else(|| is_upstream_adapter_failure(&error).then_some(RetryableFailureClass::Transient));
    if class.is_some() {
        error.retry_after_seconds = response.retry_after_seconds();
    }
    error.actual_upstream_status = response.status();
    if error.upstream_code.is_none() && error.code.starts_with("upstream_") {
        error.upstream_code = Some(error.code.clone());
    }
    Failure::new(error, class)
}

/// For the log alone, because nobody is there to read it.
pub(super) fn client_gone() -> AppError {
    let status = StatusCode::from_u16(499).expect("a valid status");
    AppError::new(status, CLIENT_GONE, "client disconnected")
}

/// Removes from an error what the client must not learn. The key of a channel is the business of
/// the operator, so its rejection looks like any other failure of the upstream.
pub(super) fn sanitize(error: &mut ApiError, mask: bool) {
    if StreamErrorDetails::of(error).is_credential_failure() {
        *error = ApiError {
            status: Some(StatusCode::BAD_GATEWAY.as_u16()),
            code: Some("upstream_error".into()),
            message: error.message.take(),
            ..ApiError::default()
        };
    }
    if mask {
        mask_error(error);
    }
}

/// Hides hosts and addresses in every text of an error, also where URP has no field for it.
pub(in crate::handlers) fn mask_error(error: &mut ApiError) {
    let ApiError {
        class,
        code,
        message,
        param,
        native,
        body,
        status: _,
        headers: _,
    } = error;
    for text in [class, code, message, param].into_iter().flatten() {
        *text = mask_sensitive_text(text);
    }
    for native in [native, body].into_iter().flatten() {
        native.retain_unknown(|_, value| {
            mask_value(value);
            true
        });
    }
}

fn mask_value(value: &mut Value) {
    match value {
        Value::String(text) => *text = mask_sensitive_text(text),
        Value::Array(items) => items.iter_mut().for_each(mask_value),
        Value::Object(members) => {
            // Google names the type of a detail by an address, `type.googleapis.com/...`.
            let texts = members.iter_mut().filter(|(name, _)| *name != "@type");
            texts.for_each(|(_, value)| mask_value(value));
        }
        _ => {}
    }
}

/// What the client gets to know of an error, which whoever made it already masked.
pub(in crate::handlers) fn client_error(error: &AppError) -> ApiError {
    match &error.reported {
        Some(reported) => ApiError {
            status: Some(error.status.as_u16()),
            ..(**reported).clone()
        },
        None => own_error(error, false),
    }
}

/// An error of the gateway itself, or of an upstream that did not explain it.
pub(super) fn own_error(error: &AppError, mask: bool) -> ApiError {
    let class = error.upstream_type.as_ref().unwrap_or(&error.error_type);
    // The name that the gateway gives to any failure of an upstream says less than this status.
    let limited = error.upstream_status == Some(StatusCode::TOO_MANY_REQUESTS.as_u16());
    let code = error
        .upstream_code
        .as_ref()
        .or((!limited).then_some(&error.code));
    ApiError {
        status: Some(error.status.as_u16()),
        class: Some(class.clone()),
        code: code.cloned(),
        message: Some(maybe_mask_sensitive_text(&error.message, mask)),
        param: error.param.clone(),
        ..ApiError::default()
    }
}

/// An error of the gateway or of the connection for the request log, which hides nothing.
pub(super) fn logged_error(error: &AppError) -> ApiError {
    let message = error.internal_message.as_ref().unwrap_or(&error.message);
    let param = error.upstream_param.as_ref().or(error.param.as_ref());
    ApiError {
        status: Some(error.upstream_status.unwrap_or(error.status.as_u16())),
        message: Some(message.clone()),
        param: param.cloned(),
        ..own_error(error, false)
    }
}

/// The connection to the upstream broke in the middle of the answer, as opposed to an error that it
/// reported, to silence, and to a failure of the gateway. The client gets the same broken
/// connection, because any ending in good order would claim that the answer is complete.
pub(super) fn is_interruption(error: &AppError) -> bool {
    error.code == crate::payload::sse::UPSTREAM_STREAM_INTERRUPTED
        // The feeder of a socket uses 504 for silence.
        || (error.code == "upstream_websocket_delivery_unknown"
            && error.status == StatusCode::BAD_GATEWAY)
}
