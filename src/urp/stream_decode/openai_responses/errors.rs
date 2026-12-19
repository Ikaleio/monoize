//! Upstream event validation and native error envelopes.

use super::nodes::wire_extra;
use crate::urp::StreamErrorDetail;
use crate::urp::decode::openai_responses::{validate_compatible_content, validate_responses_items};
use crate::urp::stream_metrics::StreamTerminalError;
use axum::http::StatusCode;
use serde_json::Value;
use std::collections::HashMap;

/// A rejected upstream event: its terminal error code and message.
pub(super) struct Rejection {
    pub(super) code: &'static str,
    pub(super) message: String,
}

/// Rejects an event whose required members are malformed, or that carries malformed media.
pub(super) fn validate_event(event: &str, data: &Value) -> Result<(), Rejection> {
    validate_shape(event, data).map_err(|message| Rejection {
        code: "responses_invalid_event",
        message,
    })?;
    let media = match event {
        "response.content_part.added" | "response.content_part.done" => {
            data.get("part").map(validate_compatible_content)
        }
        "response.output_item.added" | "response.output_item.done" => {
            data.get("item").map(validate_responses_items)
        }
        "response.completed" | "response.failed" | "response.incomplete" => data
            .get("response")
            .and_then(|response| response.get("output"))
            .map(validate_responses_items),
        _ => None,
    };
    match media {
        Some(Err(message)) => Err(Rejection {
            code: "malformed_media",
            message,
        }),
        _ => Ok(()),
    }
}

fn validate_shape(event: &str, data: &Value) -> Result<(), String> {
    if !data.is_object() {
        return Err(format!("{event} payload must be an object"));
    }
    let required = match event {
        "response.created"
        | "response.in_progress"
        | "response.queued"
        | "response.completed"
        | "response.incomplete"
        | "response.failed"
        | "response.cancelled" => Some("response"),
        "response.output_item.added" | "response.output_item.done" => Some("item"),
        "response.content_part.added" | "response.content_part.done" => Some("part"),
        _ => None,
    };
    if let Some(field) = required {
        let object = data
            .get(field)
            .and_then(Value::as_object)
            .ok_or_else(|| format!("{event}.{field} must be an object"))?;
        if field == "response" {
            if object.get("output").is_some_and(|value| !value.is_array()) {
                return Err(format!("{event}.response.output must be an array"));
            }
            if is_terminal(event)
                && let Some(status) = object.get("status")
                && status.as_str() != event.strip_prefix("response.")
            {
                return Err(format!("{event} conflicts with response.status"));
            }
        }
    }
    if matches!(
        event,
        "response.output_text.delta"
            | "response.audio.delta"
            | "response.audio.transcript.delta"
            | "response.refusal.delta"
            | "response.reasoning_text.delta"
            | "response.reasoning_summary_text.delta"
            | "response.function_call_arguments.delta"
            | "response.custom_tool_call_input.delta"
    ) && !data.get("delta").is_some_and(Value::is_string)
    {
        return Err(format!("{event}.delta must be a string"));
    }
    Ok(())
}

pub(super) fn is_terminal(event: &str) -> bool {
    matches!(
        event,
        "response.completed" | "response.incomplete" | "response.failed" | "response.cancelled"
    )
}

/// The canonical `Error` members of a native `error` event or a failed response, and the
/// terminal error recorded for it.
pub(super) struct NativeError {
    pub(super) code: Option<String>,
    pub(super) message: String,
    pub(super) detail: StreamErrorDetail,
    pub(super) extra_body: HashMap<String, Value>,
    pub(super) terminal: StreamTerminalError,
    pub(super) reported_error: crate::upstream::UpstreamErrorFields,
}

/// Members of the error object and of its frame that the typed detail owns.
const ERROR_TYPED_MEMBERS: [&str; 7] = [
    "code",
    "message",
    "type",
    "param",
    "status",
    "status_code",
    "headers",
];

fn status_member(owner: &Value, key: &str) -> Option<u16> {
    owner
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|status| u16::try_from(status).ok())
}

fn object_member(owner: &Value, key: &str) -> Option<serde_json::Map<String, Value>> {
    owner.get(key).and_then(Value::as_object).cloned()
}

pub(super) fn native_error(event_name: &str, data: &Value, reported: bool) -> NativeError {
    let nested_error = if event_name == "response.failed" {
        data.get("response")
            .and_then(|response| response.get("error"))
    } else {
        data.get("error")
    };
    let error = nested_error.unwrap_or(if event_name == "response.failed" {
        &Value::Null
    } else {
        data
    });
    let member = |key: &str| {
        error
            .get(key)
            .and_then(Value::as_str)
            .or_else(|| data.get(key).and_then(Value::as_str))
    };
    let code = member("code").map(str::to_string);
    let message = member("message")
        .or_else(|| data.as_str())
        .unwrap_or("upstream error")
        .to_string();
    let detail = StreamErrorDetail {
        status: status_member(error, "status").or_else(|| status_member(data, "status")),
        status_code: status_member(error, "status_code")
            .or_else(|| status_member(data, "status_code")),
        error_type: member("type")
            .filter(|kind| *kind != event_name)
            .map(str::to_string),
        param: error
            .get("param")
            .or_else(|| data.get("param"))
            .map(|param| param.as_str().map(str::to_string)),
        // A frame without a nested error object is the error itself: its `headers` are
        // frame-level.
        headers: object_member(data, "headers"),
        error_headers: nested_error.and_then(|error| object_member(error, "headers")),
    };
    let http_status = detail
        .http_status()
        .filter(|status| (400..=599).contains(status))
        .unwrap_or(StatusCode::BAD_REQUEST.as_u16());
    let mut extra_body = wire_extra(error, &ERROR_TYPED_MEMBERS);
    for (key, value) in wire_extra(data, &ERROR_TYPED_MEMBERS) {
        if !matches!(key.as_str(), "error" | "response") {
            extra_body.entry(key).or_insert(value);
        }
    }
    NativeError {
        reported_error: if !reported {
            Default::default()
        } else if let Some(error) = nested_error {
            crate::upstream::UpstreamErrorFields::from_json(error)
        } else {
            crate::upstream::UpstreamErrorFields::from_members(|key| {
                let value = data.get(key).and_then(Value::as_str)?;
                (key != "type" || value != event_name).then_some(value)
            })
        },
        terminal: StreamTerminalError {
            code: code
                .clone()
                .unwrap_or_else(|| "upstream_stream_error".to_string()),
            message: message.clone(),
            http_status,
            error_type: detail.error_type.clone(),
            param: detail.param.clone().flatten(),
        },
        code,
        message,
        detail,
        extra_body,
    }
}
