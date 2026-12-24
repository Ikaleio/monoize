//! Errors that answer a request, and what they mean from one protocol to another.

use super::value::{Object, Put};
use crate::urp::{ApiError, Layout, Native, Protocol, Reader, Slot};
use serde_json::{Map, Value};

/// A failure for which every protocol has its own name and its own HTTP status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reason {
    /// The model cannot read a conversation this long. Agents compact it when they learn that.
    TooLong,
    /// A budget that does not come back within minutes is used up.
    Quota,
    RateLimit,
    Overload,
}

const NAMES: [(&str, Reason); 10] = [
    ("context_length_exceeded", Reason::TooLong),
    ("project_spend_limit_exceeded", Reason::Quota),
    ("enforced_spend_limit_reached", Reason::Quota),
    ("rate_limit_exceeded", Reason::RateLimit),
    ("rate_limit_error", Reason::RateLimit),
    ("RESOURCE_EXHAUSTED", Reason::RateLimit),
    ("server_is_overloaded", Reason::Overload),
    ("service_unavailable_error", Reason::Overload),
    ("overloaded_error", Reason::Overload),
    ("UNAVAILABLE", Reason::Overload),
];

/// How Messages and Gemini say [`Reason::TooLong`], for which they have no code.
const TOO_LONG: [&str; 5] = [
    "context window",
    "context length",
    "prompt is too long",
    "input is too long",
    "exceeds the maximum number of tokens",
];

impl Reason {
    pub fn of(error: &ApiError) -> Option<Self> {
        let named = |name: &Option<String>| {
            let name = name.as_deref()?;
            NAMES
                .iter()
                .find_map(|(known, reason)| (*known == name).then_some(*reason))
        };
        let is_too_long = || {
            let message = error.message.as_deref()?.to_ascii_lowercase();
            let refused = matches!(error.status, None | Some(400 | 413));
            (refused && TOO_LONG.iter().any(|text| message.contains(text))).then_some(Self::TooLong)
        };
        match &error.code {
            Some(_) => named(&error.code).or_else(|| named(&error.class)),
            None => is_too_long().or_else(|| named(&error.class)),
        }
    }
}

/// Reads the body of a failed request. `read` reads the error object in it. Any other body stays
/// as it is, for a client of the same protocol.
pub(super) fn decode(
    origin: Protocol,
    body: Value,
    read: impl FnOnce(Value) -> Result<(ApiError, Slot), Value>,
) -> ApiError {
    let Value::Object(object) = body else {
        return ApiError::default();
    };
    let mut reader = Reader::new(object);
    let error = reader.take_slot("error", read).unwrap_or_default();
    ApiError {
        body: Some(Native::new(origin, reader.finish())),
        ..error
    }
}

/// Writes the body of a failed request, and its HTTP status. `write` writes the error object, and
/// `around` the other members that the protocol wants in the body.
/// Takes what `origin` wrote around its error. `None` when the error is of another protocol.
pub(super) fn take_layout(error: &mut ApiError, origin: Protocol) -> Option<Layout> {
    let native = error.native.take_if(|native| native.origin() == origin)?;
    Some(native.into_layout(origin).unwrap_or_default())
}

pub(super) fn encode(
    origin: Protocol,
    mut error: ApiError,
    write: impl FnOnce(ApiError) -> (u16, Object),
    around: impl FnOnce(&mut Object),
) -> (u16, Value) {
    let layout = error.body.take();
    let layout = layout.and_then(|native| native.into_layout(origin));
    let mut object = Map::new();
    if let Some(layout) = layout {
        let status = error.status.unwrap_or(BAD_GATEWAY);
        if layout.is_typed("error") {
            object.put("error", write(error).1);
        }
        return (status, Value::Object(layout.fill(object)));
    }
    around(&mut object);
    let (status, error) = write(error);
    object.put("error", error);
    (status, Value::Object(object))
}

pub(super) const BAD_GATEWAY: u16 = 502;
