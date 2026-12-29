//! Errors, inside a response object and as a frame of their own.

use super::{ORIGIN, typed};
use crate::urp::{
    ApiError, Layout, Native, Reader, Slot, Spelling,
    codec::failure::{self, BAD_GATEWAY, Reason},
    codec::openai,
    codec::value::{Object, Parsed, Put, exactly, filled, string},
};
use serde_json::{Map, Value};

const HEADERS: &str = "headers";
const STATUSES: [&str; 2] = ["status", "status_code"];

/// Reads the `error` member of a response object.
pub(super) fn read(value: Value) -> Result<(ApiError, Slot), Value> {
    read_nested(value, Map::new())
}

/// Reads an error object. `headers` are those of the frame around it, which win over its own.
fn read_nested(value: Value, mut headers: Object) -> Result<(ApiError, Slot), Value> {
    let Value::Object(object) = value else {
        return Err(value);
    };
    let mut reader = Reader::new(object);
    take_headers(&mut reader, &mut headers);
    let status = take_status(&mut reader);
    let error = openai::error(ORIGIN, reader);
    let error = ApiError {
        status: status.or(error.status),
        headers,
        ..error
    };
    Ok((error, Slot::Typed(Spelling::Plain)))
}

/// Reads an error frame, which holds the error or is one itself.
pub(super) fn read_frame(frame: &mut Reader) -> ApiError {
    let _ = frame.take("type", exactly("error"));
    let mut headers = Map::new();
    take_headers(frame, &mut headers);
    let status = take_status(frame);
    if frame.peek("error").is_some_and(Value::is_object) {
        let error = frame.take_slot("error", |value| read_nested(value, headers));
        let error = error.unwrap_or_default();
        return ApiError {
            status: error.status.or(status),
            ..error
        };
    }
    ApiError {
        status,
        class: None,
        code: frame.take("code", filled),
        message: frame.take("message", string),
        param: frame.take("param", string),
        headers,
        native: None,
        body: None,
    }
}

pub fn decode_error(body: Value) -> ApiError {
    failure::decode(ORIGIN, body, read)
}

pub fn encode_error(error: ApiError) -> (u16, Value) {
    failure::encode(ORIGIN, error, write_body, |_| {})
}

/// Writes an error as HTTP has it. Unlike the one inside a response, it names its class.
fn write_body(mut error: ApiError) -> (u16, Object) {
    let native = error.native.as_ref().map(Native::origin);
    if native != Some(ORIGIN) {
        return openai::write_error(error);
    }
    // These stand in the status line and in the header section.
    error.headers.clear();
    let status = error.status.unwrap_or(BAD_GATEWAY);
    let mut object = write(error);
    for key in STATUSES {
        object.shift_remove(key);
    }
    (status, object)
}

fn take_headers(reader: &mut Reader, headers: &mut Object) {
    let own = reader.peek(HEADERS).and_then(Value::as_object);
    let names: Vec<String> = own.into_iter().flat_map(Map::keys).cloned().collect();
    reader.group(HEADERS, |own| {
        for name in names {
            if headers.contains_key(&name) {
                continue;
            }
            if let Some(value) = own.take(&name, Ok::<_, Value>) {
                headers.insert(name, value);
            }
        }
    });
}

fn take_status(reader: &mut Reader) -> Option<u16> {
    let status = |value: Value| -> Parsed<u16> {
        let code = value.as_u64().and_then(|code| u16::try_from(code).ok());
        code.ok_or(value)
    };
    STATUSES.iter().find_map(|key| reader.take(key, status))
}

/// Writes the members that `layout` had for the status and the headers.
fn write_transport(
    status: Option<u16>,
    headers: &mut Object,
    layout: &Layout,
    object: &mut Object,
) {
    for key in STATUSES {
        if layout.is_typed(key) {
            object.put_some(key, status);
        }
    }
    let Some(own) = layout.nested(HEADERS) else {
        return;
    };
    let names: Vec<String> = headers.keys().cloned().collect();
    let mut written = Map::new();
    for name in names.into_iter().filter(|name| own.is_typed(name)) {
        written.extend(headers.shift_remove(&name).map(|value| (name, value)));
    }
    object.put(HEADERS, written);
}

pub(super) fn write(error: ApiError) -> Object {
    let translated = translate(&error);
    let ApiError {
        status,
        class,
        code,
        message,
        param,
        mut headers,
        native,
        body: _,
    } = error;
    let mut object = Map::new();
    let Some(layout) = native.and_then(|native| native.into_layout(ORIGIN)) else {
        object.put("code", translated);
        object.put("message", message.unwrap_or_default());
        return object;
    };
    if code.is_none() && layout.is_typed("code") {
        // The provider wrote the status as the code.
        object.put_some("code", status);
    } else {
        object.put_some("code", code);
    }
    object.put_some("message", message);
    object.put_some("type", class);
    object.put_some("param", param);
    write_transport(status, &mut headers, &layout, &mut object);
    layout.fill(object)
}

/// Writes the members of an error frame around those that `layout` had. Without a layout, the
/// frame is the error itself, as the protocol documents it.
pub(super) fn write_frame(mut error: ApiError, layout: Option<&Layout>) -> Object {
    let mut object = typed("error");
    let nested = layout.is_some_and(|layout| layout.is_typed("error"));
    if let Some(layout) = layout {
        write_transport(error.status, &mut error.headers, layout, &mut object);
    }
    if nested {
        object.put("error", write(error));
        return object;
    }
    let translated = translate(&error);
    let ApiError {
        // Only a frame on a socket has these.
        status: _,
        headers: _,
        // The frame has only the code, which stands for the class as well.
        class: _,
        code,
        message,
        param,
        native: _,
        body: _,
    } = error;
    match layout {
        Some(_) => object.put("code", code),
        None => object.put("code", translated),
    }
    object.put("message", message);
    object.put("param", param);
    object
}

/// The code of a failure. Clients decide by it whether to try again or to compact.
fn translate(error: &ApiError) -> String {
    let native = error.native.as_ref().map(Native::origin) == Some(ORIGIN);
    let code = match (Reason::of(error), &error.code) {
        (_, Some(code)) if native => code,
        (Some(Reason::TooLong), _) => "context_length_exceeded",
        (Some(Reason::Quota), _) => "insufficient_quota",
        (Some(Reason::Overload), _) => "server_is_overloaded",
        (_, Some(code)) => code,
        (Some(Reason::RateLimit), None) => "rate_limit_exceeded",
        (None, None) => match (error.class.as_deref(), error.status) {
            (Some("billing_error"), _) | (_, Some(402)) => "insufficient_quota",
            (_, Some(429)) => "rate_limit_exceeded",
            (_, Some(503 | 529)) => "server_is_overloaded",
            (Some("invalid_request_error" | "INVALID_ARGUMENT"), _)
            | (_, Some(400 | 413 | 422)) => "invalid_prompt",
            _ => "server_error",
        },
    };
    code.to_owned()
}
