//! Parsers for [`Reader::take`](crate::urp::Reader::take), and small builders for encoders.
//!
//! A parser returns the value unchanged when the typed field cannot hold it, and the member then
//! stays in the layout.

use super::seal;
use crate::urp::{Protocol, Schema, SchemaDialect, Sealed, Spelling};
use serde_json::{Map, Number, Value};

pub(super) type Object = Map<String, Value>;
pub(super) type Parsed<T> = Result<T, Value>;

pub(super) fn string(value: Value) -> Parsed<String> {
    match value {
        Value::String(text) => Ok(text),
        other => Err(other),
    }
}

/// A string for a field that means nothing when it is empty, such as an id.
pub(super) fn filled(value: Value) -> Parsed<String> {
    match value {
        Value::String(text) if !text.is_empty() => Ok(text),
        other => Err(other),
    }
}

pub(super) fn number(value: Value) -> Parsed<Number> {
    match value {
        Value::Number(number) => Ok(number),
        other => Err(other),
    }
}

pub(super) fn unsigned(value: Value) -> Parsed<u64> {
    value.as_u64().ok_or(value)
}

pub(super) fn small(value: Value) -> Parsed<u32> {
    value
        .as_u64()
        .and_then(|number| u32::try_from(number).ok())
        .ok_or(value)
}

pub(super) fn signed(value: Value) -> Parsed<i64> {
    value.as_i64().ok_or(value)
}

pub(super) fn boolean(value: Value) -> Parsed<bool> {
    value.as_bool().ok_or(value)
}

/// A flag whose typed field cannot tell `false` from absence.
pub(super) fn truth(value: Value) -> Parsed<bool> {
    if value == Value::Bool(true) {
        Ok(true)
    } else {
        Err(value)
    }
}

/// An object that is not empty, for a field that cannot tell `{}` from absence.
pub(super) fn members(value: Value) -> Parsed<Object> {
    match value {
        Value::Object(object) if !object.is_empty() => Ok(object),
        other => Err(other),
    }
}

pub(super) fn object(value: Value) -> Parsed<Value> {
    if value.is_object() {
        Ok(value)
    } else {
        Err(value)
    }
}

/// A member with one known value, which the kind of the typed value already tells.
pub(super) fn exactly(expected: &str) -> impl FnOnce(Value) -> Parsed<()> {
    move |value| {
        if value == expected {
            Ok(())
        } else {
            Err(value)
        }
    }
}

/// A string whose native spelling has to survive, because several of them mean the same.
pub(super) fn token(value: Value) -> Parsed<(String, Spelling)> {
    filled(value).map(|text| (text.clone(), Spelling::Token(text)))
}

/// One string or a list of them.
pub(super) fn strings(value: Value) -> Parsed<(Vec<String>, Spelling)> {
    match value {
        Value::String(text) => Ok((vec![text], Spelling::Plain)),
        Value::Array(items) if !items.is_empty() && items.iter().all(Value::is_string) => {
            let items = items.into_iter().filter_map(|item| string(item).ok());
            Ok((items.collect(), Spelling::List))
        }
        other => Err(other),
    }
}

/// The arguments of a call that the protocol writes as an object.
pub(super) fn json_text(value: Value) -> Parsed<String> {
    Ok(value.to_string())
}

/// Reads sealed state, also when a client of `carrier` brings back that of another protocol.
pub(super) fn sealed(carrier: Protocol) -> impl FnOnce(Value) -> Parsed<Sealed> {
    move |value| match seal::open(&value) {
        Some(sealed) => Ok(sealed),
        None => filled(value).map(|text| Sealed::new(carrier, text)),
    }
}

pub(super) fn json_schema(value: Value) -> Parsed<Schema> {
    object(value).map(|value| Schema {
        dialect: SchemaDialect::JsonSchema,
        value,
    })
}

pub(super) fn is_filled(value: Option<&Value>) -> bool {
    value
        .and_then(Value::as_str)
        .is_some_and(|text| !text.is_empty())
}

/// Whether a member says nothing, as providers write it next to one that does.
pub(super) fn is_blank(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::Object(members) => members.is_empty(),
        Value::Bool(_) | Value::Number(_) => false,
    }
}

pub(super) trait Put {
    fn put(&mut self, key: &str, value: impl Into<Value>);

    /// Writes a member only when it has a value.
    fn put_some(&mut self, key: &str, value: Option<impl Into<Value>>);
}

impl Put for Object {
    fn put(&mut self, key: &str, value: impl Into<Value>) {
        self.insert(key.to_owned(), value.into());
    }

    fn put_some(&mut self, key: &str, value: Option<impl Into<Value>>) {
        if let Some(value) = value {
            self.put(key, value);
        }
    }
}
