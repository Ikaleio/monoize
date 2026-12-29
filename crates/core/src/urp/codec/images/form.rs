//! Multipart forms.
//!
//! A decoder sees the text parts of a form as one JSON object, so that it reads a form like a JSON
//! body: `svg[model]` is a member of `svg`, and parts that share a name are a list.

use super::openai::{ORIGIN, WORDS, purpose_of, slot};
use super::options;
use super::picture::media;
use crate::media::bytes::infer_mime;
use crate::payload;
use crate::urp::{
    Kind, Layout, Media, Node, OpaqueLevel, Reader, Role, Slot, Source,
    codec::opaque,
    codec::value::{Object, Put, filled, string},
};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use reqwest::multipart::{Form, Part};
use serde_json::{Map, Value};
use std::io::{self, Read};

/// The member of a request layout that lists the names of all parts in their order. Its presence
/// tells that the request was a form.
pub(super) const ORDER: &str = "multipart/form-data";

/// One part of a form.
#[derive(Debug, Clone, PartialEq)]
pub struct FormField {
    pub name: String,
    pub value: FormValue,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FormValue {
    Text(String),
    /// Any part with a file name, and every `image`, `image[]`, `mask` and `markup`.
    File {
        filename: Option<String>,
        media_type: Option<String>,
        /// Standard padded Base64, which can be a reference to a file on disk.
        data: String,
    },
}

impl FormField {
    /// Whether this is the part that `name` stood for in the order of the client.
    fn stands_for(&self, name: &str) -> bool {
        match self.value {
            FormValue::Text(_) => self.name == name,
            FormValue::File { .. } => slot(&self.name) == slot(name),
        }
    }
}

/// Splits a form into the object of its text parts and the nodes of its files.
pub(super) fn split(fields: Vec<FormField>) -> (Object, Vec<Node>) {
    let mut body = Map::new();
    let mut files = Vec::new();
    let mut order = Vec::with_capacity(fields.len());
    for FormField { name, value } in fields {
        order.push(Value::from(name.as_str()));
        match value {
            FormValue::Text(text) => {
                let value = scalar(&name, text);
                insert(&mut body, name, value);
            }
            FormValue::File {
                filename,
                media_type,
                data,
            } => files.push(read_file(&name, filename, media_type, data)),
        }
    }
    body.put(ORDER, order);
    (body, files)
}

/// A number or a flag, unless the member holds words.
fn scalar(name: &str, text: String) -> Value {
    let words = name.contains('[') || WORDS.contains(&name) || options::is_text(name);
    match serde_json::from_str(&text) {
        Ok(value @ (Value::Number(_) | Value::Bool(_))) if !words && format!("{value}") == text => {
            value
        }
        _ => Value::String(text),
    }
}

fn insert(body: &mut Object, name: String, value: Value) {
    if let Some((parent, child)) = nested(&name)
        && let Value::Object(inner) = body.entry(parent).or_insert_with(|| Map::new().into())
    {
        return insert(inner, child, value);
    }
    match body.get_mut(&name) {
        Some(Value::Array(values)) => values.push(value),
        Some(first) => *first = Value::Array(vec![first.take(), value]),
        None => body.put(&name, value),
    }
}

/// Splits `svg[reasoning][effort]` into `svg` and `reasoning[effort]`.
fn nested(name: &str) -> Option<(&str, String)> {
    let (parent, rest) = name.split_once('[')?;
    let (child, rest) = rest.split_once(']')?;
    let complete = rest.is_empty() || (rest.starts_with('[') && rest.ends_with(']'));
    (!parent.is_empty() && !child.is_empty() && complete)
        .then(|| (parent, format!("{child}{rest}")))
}

fn read_file(
    name: &str,
    filename: Option<String>,
    media_type: Option<String>,
    data: String,
) -> Node {
    let mut part = Map::new();
    part.put_some("filename", filename);
    part.put_some("media_type", media_type);
    let Some(purpose) = purpose_of(name) else {
        part.put("data", data);
        return opaque(ORIGIN, Role::User, OpaqueLevel::Part, name, part.into());
    };
    let mut part = Reader::new(part);
    let filename = part.take("filename", string);
    let named = part.take("media_type", filled);
    let known = || infer_mime(&data, filename.as_deref()).map(str::to_owned);
    let media = Media {
        media_type: named.or_else(known),
        filename,
        purpose,
        ..media(Source::Inline { data })
    };
    Node::new(Role::User, Kind::Media(Box::new(media))).with_native(ORIGIN, part.finish())
}

/// Whether the client sent a form.
pub(super) fn is_form(layout: &Layout) -> bool {
    matches!(layout.get(ORDER), Some(Slot::List(_)))
}

/// Writes the parts in the order of the client, see [`Layout::tokens`]. New parts follow them.
pub(super) fn join<'a>(
    body: Object,
    files: Vec<FormField>,
    order: impl Iterator<Item = &'a str>,
) -> Vec<FormField> {
    let mut rest = Vec::with_capacity(body.len() + files.len());
    for (name, value) in body {
        flatten(name, value, &mut rest);
    }
    rest.extend(files);
    let mut fields = Vec::with_capacity(rest.len());
    for name in order {
        if let Some(at) = rest.iter().position(|field| field.stands_for(name)) {
            let FormField { value, .. } = rest.remove(at);
            let name = name.to_owned();
            fields.push(FormField { name, value });
        }
    }
    fields.extend(rest);
    fields
}

fn flatten(name: String, value: Value, fields: &mut Vec<FormField>) {
    let text = match value {
        Value::Object(members) => {
            for (key, value) in members {
                flatten(format!("{name}[{key}]"), value, fields);
            }
            return;
        }
        Value::Array(values) => {
            for value in values {
                flatten(name.clone(), value, fields);
            }
            return;
        }
        Value::String(text) => text,
        other => other.to_string(),
    };
    let value = FormValue::Text(text);
    fields.push(FormField { name, value });
}

/// The form for the HTTP client.
pub fn form_from_fields(fields: Vec<FormField>) -> Result<Form, String> {
    let mut form = Form::new();
    for FormField { name, value } in fields {
        form = match value {
            FormValue::Text(text) => {
                let text = whole(text).map_err(|error| format!("field {name}: {error}"))?;
                form.text(name, text)
            }
            FormValue::File {
                filename,
                media_type,
                data,
            } => {
                let mut part =
                    file_part(data).map_err(|error| format!("invalid file {name}: {error}"))?;
                if let Some(filename) = filename {
                    let filename = whole(filename).map_err(|error| error.to_string())?;
                    part = part.file_name(filename);
                }
                if let Some(media_type) = media_type {
                    part = part
                        .mime_str(&media_type)
                        .map_err(|error| format!("invalid media type of {name}: {error}"))?;
                }
                form.part(name, part)
            }
        };
    }
    Ok(form)
}

/// A form has no place for a reference to a text on disk.
fn whole(text: String) -> io::Result<String> {
    if !payload::has_large_text(&text) {
        return Ok(text);
    }
    let mut whole = String::with_capacity(payload::text_len(&text));
    payload::text_reader(&text)?.read_to_string(&mut whole)?;
    Ok(whole)
}

/// A large file goes out from the disk.
fn file_part(data: String) -> io::Result<Part> {
    if payload::has_large_text(&data) {
        let size = decoded_len(&data)?;
        let bytes = reqwest::Body::wrap_stream(payload::base64_stream(data));
        return Ok(Part::stream_with_length(bytes, size));
    }
    let bytes = BASE64_STANDARD.decode(data).map_err(io::Error::other)?;
    Ok(Part::bytes(bytes))
}

/// The number of bytes behind a Base64 text, of which only the end is read.
pub(crate) fn decoded_len(data: &str) -> io::Result<u64> {
    let payload = payload::current().unwrap_or_default();
    let mut end = String::new();
    match payload.parts(data).last() {
        Some(payload::Part::Spool(spool)) => {
            let mut last_two = spool.reader_at(spool.len().saturating_sub(2))?;
            last_two.read_to_string(&mut end)?;
        }
        Some(payload::Part::Inline(text)) => end.push_str(&text[text.len().saturating_sub(2)..]),
        None => {}
    }
    let padding = end.bytes().filter(|byte| *byte == b'=').count();
    Ok((payload::text_len(data) / 4 * 3).saturating_sub(padding) as u64)
}
