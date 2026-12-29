//! The error object of a failed response.

use super::ORIGIN;
use crate::urp::{
    ApiError, Native, Reader, Slot, Spelling,
    codec::failure::{self, BAD_GATEWAY, Reason},
    codec::value::{Object, Put, filled, string},
};
use serde_json::{Map, Value};

/// The classes of this protocol, with the HTTP status that each one stands for.
const CLASSES: [(u16, &str); 11] = [
    (400, "invalid_request_error"),
    (401, "authentication_error"),
    (402, "billing_error"),
    (403, "permission_error"),
    (404, "not_found_error"),
    (409, "conflict_error"),
    (413, "request_too_large"),
    (429, "rate_limit_error"),
    (500, "api_error"),
    (504, "timeout_error"),
    (529, "overloaded_error"),
];

/// Codes of other protocols that come without a status.
const CODES: [(&str, &str); 3] = [
    ("rate_limit_exceeded", "rate_limit_error"),
    ("insufficient_quota", "billing_error"),
    ("context_length_exceeded", "invalid_request_error"),
];

const DETAILS: &str = "details";
const DETAIL_CODE: &str = "error_code";

pub(super) fn read(object: Object) -> ApiError {
    let mut reader = Reader::new(object);
    let code = reader.group(DETAILS, |details| details.take(DETAIL_CODE, filled));
    ApiError {
        class: reader.take("type", filled),
        code: code.flatten(),
        message: reader.take("message", string),
        native: Some(Native::new(ORIGIN, reader.finish())),
        ..ApiError::default()
    }
}

pub fn decode_error(body: Value) -> ApiError {
    failure::decode(ORIGIN, body, |value| match value {
        Value::Object(object) => Ok((read(object), Slot::Typed(Spelling::Plain))),
        other => Err(other),
    })
}

/// `request_id` is the one of the gateway, unless the provider wrote its own.
pub fn encode_error(error: ApiError, request_id: Option<&str>) -> (u16, Value) {
    failure::encode(ORIGIN, error, write_with_status, |body| {
        body.put("type", "error");
        body.put_some("request_id", request_id);
    })
}

pub(super) fn write(error: ApiError) -> Object {
    write_with_status(error).1
}

fn write_with_status(error: ApiError) -> (u16, Object) {
    let reason = Reason::of(&error);
    let ApiError {
        status,
        class,
        code,
        message,
        // No member of this protocol names a parameter or repeats HTTP headers.
        param: _,
        headers: _,
        native,
        body: _,
    } = error;
    let mut object = Map::new();
    let details = |code: &str| Map::from_iter([(DETAIL_CODE.to_owned(), Value::from(code))]);
    if let Some(layout) = native.and_then(|native| native.into_layout(ORIGIN)) {
        object.put_some("type", class);
        object.put_some("message", message);
        let nested = layout.nested(DETAILS);
        if nested.is_some_and(|nested| nested.is_typed(DETAIL_CODE)) {
            object.put_some(DETAILS, code.as_deref().map(details));
        }
        return (status.unwrap_or(BAD_GATEWAY), layout.fill(object));
    }
    let (status, class) = match reason {
        Some(Reason::TooLong) => (400, "invalid_request_error".to_owned()),
        Some(Reason::Quota | Reason::RateLimit) => (429, "rate_limit_error".to_owned()),
        Some(Reason::Overload) => (529, "overloaded_error".to_owned()),
        None if status == Some(503) => (529, "overloaded_error".to_owned()),
        None => (
            status.unwrap_or(BAD_GATEWAY),
            translate(class, code, status),
        ),
    };
    object.put("type", class);
    let mut message = message.unwrap_or_default();
    if reason == Some(Reason::TooLong) {
        message = overflow(message);
    }
    object.put("message", message);
    if reason == Some(Reason::Quota) {
        object.put(DETAILS, details("enforced_spend_limit_reached"));
    }
    (status, object)
}

/// Messages clients use the excess to decide how far back to trim when even the summary
/// request overflows. Never substitute a requested output budget for the actual input size.
fn overflow(message: String) -> String {
    use regex::Regex;
    use std::sync::LazyLock;
    static INPUT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:input token count \(|messages resulted in |input has )([0-9]+)")
            .unwrap()
    });
    static LIMIT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:maximum number of tokens allowed \(|maximum context length is |maximum input token limit (?:of )?)([0-9]+)").unwrap()
    });
    if message.starts_with("prompt is too long") {
        return message;
    }
    let number = |pattern: &Regex| pattern.captures(&message)?[1].parse::<u64>().ok();
    match (number(&INPUT), number(&LIMIT)) {
        (Some(input), Some(limit)) if input > limit => {
            format!("prompt is too long: {input} tokens > {limit} maximum. {message}")
        }
        _ => format!("prompt is too long: {message}"),
    }
}

fn translate(class: Option<String>, code: Option<String>, status: Option<u16>) -> String {
    // The gateway calls each of its own errors an invalid request, which says less than a status.
    let known = |name: &String| {
        let is_known = CLASSES.iter().any(|(_, class)| class == name);
        is_known && (name != CLASSES[0].1 || status.is_none())
    };
    if let Some(class) = class.filter(known) {
        return class;
    }
    let by_code = CODES
        .iter()
        .find_map(|(name, class)| (code.as_deref() == Some(*name)).then_some(*class));
    let by_status = || {
        let status = status?;
        let exact = CLASSES.iter().find(|(known, _)| *known == status);
        exact
            .map(|(_, class)| *class)
            .or((400..500).contains(&status).then_some(CLASSES[0].1))
    };
    by_code.or_else(by_status).unwrap_or("api_error").to_owned()
}
