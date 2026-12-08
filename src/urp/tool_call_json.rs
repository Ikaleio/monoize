use crate::payload::{self, JsonInput, ReadError, SpoolWriter};
use serde_json::{Number, Value};
use std::borrow::Cow;
use std::io::{self, Read};

/// Parses the argument text, keeping decoded large strings in the payload spool.
pub(crate) fn parse_tool_call_json(raw: &str) -> Result<Value, ReadError> {
    if !payload::has_large_text(raw) {
        return Ok(serde_json::from_str(raw)?);
    }
    let scope = payload::current().expect("large text belongs to a payload scope");
    let mut input = JsonInput::new(scope);
    let mut reader = payload::text_reader(raw).map_err(ReadError::Spool)?;
    let mut chunk = vec![0; payload::CHUNK];
    loop {
        let read = reader.read(&mut chunk).map_err(ReadError::Spool)?;
        if read == 0 {
            return input.finish();
        }
        input.push(&chunk[..read])?;
    }
}

/// Serializes a structured argument, escaping large fields before storing the JSON text.
pub(crate) fn serialize_tool_call_json(value: &Value) -> io::Result<String> {
    if !payload::contains_large(value) {
        return Ok(value.to_string());
    }
    let scope = payload::current().expect("large text belongs to a payload scope");
    let mut spool = SpoolWriter::new()?;
    payload::write_json(&mut spool, value, Some(&scope))?;
    Ok(scope.insert(spool.finish()?))
}

pub(crate) fn argument_text(value: &Value) -> io::Result<String> {
    match value {
        Value::String(text) => Ok(text.clone()),
        _ => serialize_tool_call_json(value),
    }
}

/// Rewrite JSON numbers that are integer-valued floats into JSON integers.
///
/// Some upstreams (notably Grok/xAI structured tool calls) emit `4338.0` for
/// whole numbers. Clients such as Codex deserialize those fields as `i32`/`u64`
/// and reject the float form. Numbers that are already integers, non-finite,
/// not integer-valued, or outside `i64` stay unchanged.
pub fn integerize_json_floats(value: &mut Value) -> bool {
    match value {
        Value::Number(number) => {
            if number.as_i64().is_some() || number.as_u64().is_some() {
                return false;
            }
            let Some(float) = number.as_f64() else {
                return false;
            };
            if !float.is_finite() {
                return false;
            }
            if float < i64::MIN as f64 || float > i64::MAX as f64 {
                return false;
            }
            let integer = float as i64;
            if integer as f64 != float {
                return false;
            }
            *number = Number::from(integer);
            true
        }
        Value::Array(values) => {
            let mut changed = false;
            for value in values {
                changed |= integerize_json_floats(value);
            }
            changed
        }
        Value::Object(map) => {
            let mut changed = false;
            for value in map.values_mut() {
                changed |= integerize_json_floats(value);
            }
            changed
        }
        Value::Null | Value::Bool(_) | Value::String(_) => false,
    }
}

/// Parse tool-call `arguments` JSON and rewrite integer-valued floats.
/// Non-JSON strings, including partial fragments, are returned unchanged. So is a bare
/// number: in a stream it is a fragment, such as the `1.0` of a version string.
pub fn integerize_tool_call_arguments_json(raw: &str) -> Cow<'_, str> {
    let Ok(mut value) = parse_tool_call_json(raw) else {
        return Cow::Borrowed(raw);
    };
    if value.is_number() || !integerize_json_floats(&mut value) {
        return Cow::Borrowed(raw);
    }
    serialize_tool_call_json(&value).map_or(Cow::Borrowed(raw), Cow::Owned)
}

/// Owned wire form of tool-call arguments after integer-valued float rewrite.
pub fn tool_call_arguments_for_wire(arguments: impl AsRef<str>) -> String {
    integerize_tool_call_arguments_json(arguments.as_ref()).into_owned()
}
