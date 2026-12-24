//! Error objects, which stand in a body, a stream frame or a choice.

use super::ORIGIN;
use crate::urp::{
    ApiError, Reader, Slot, Spelling,
    codec::failure::{self, BAD_GATEWAY},
    codec::openai,
    codec::value::{Object, Put, filled},
};
use serde_json::{Map, Value};

/// The finish reason of an answer that broke off.
pub(super) const FINISH: &str = "error";

const METADATA: &str = "metadata";

/// Takes the `error` member.
pub(super) fn read(reader: &mut Reader) -> Option<ApiError> {
    reader.take_slot("error", read_value)
}

fn read_value(value: Value) -> Result<(ApiError, Slot), Value> {
    match value {
        Value::Object(object) => {
            let mut inner = Reader::new(object);
            // OpenRouter names the class only here.
            let class = match inner.peek("type") {
                Some(Value::String(_)) => None,
                _ => inner
                    .group(METADATA, |metadata| metadata.take("error_type", filled))
                    .flatten(),
            };
            let mut error = openai::error(ORIGIN, inner);
            error.class = error.class.or(class);
            Ok((error, Slot::Typed(Spelling::Plain)))
        }
        Value::String(text) if !text.is_empty() => {
            let error = ApiError {
                message: Some(text),
                ..ApiError::default()
            };
            Ok((error, Slot::Typed(Spelling::Plain)))
        }
        other => Err(other),
    }
}

pub fn decode_error(body: Value) -> ApiError {
    failure::decode(ORIGIN, body, read_value)
}

pub fn encode_error(error: ApiError) -> (u16, Value) {
    failure::encode(ORIGIN, error, write_with_status, |_| {})
}

pub(super) fn write(error: ApiError) -> Object {
    write_with_status(error).1
}

fn write_with_status(mut error: ApiError) -> (u16, Object) {
    let Some(layout) = failure::take_layout(&mut error, ORIGIN) else {
        return openai::write_error(error);
    };
    // Only a socket has `headers`.
    let ApiError {
        status,
        class,
        code,
        message,
        param,
        ..
    } = error;
    let mut object = Map::new();
    let in_metadata = layout
        .nested(METADATA)
        .is_some_and(|metadata| metadata.is_typed("error_type"));
    object.put_some("message", message);
    if let Some(class) = class.as_deref().filter(|_| in_metadata) {
        let mut metadata = Map::new();
        metadata.put("error_type", class);
        object.put(METADATA, metadata);
    } else {
        object.put_some("type", class);
    }
    object.put_some("param", param);
    match (code, status) {
        (Some(code), _) => object.put("code", code),
        (None, Some(status)) if layout.is_typed("code") => object.put("code", status),
        _ => {}
    }
    (status.unwrap_or(BAD_GATEWAY), layout.fill(object))
}
