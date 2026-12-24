//! Reads a request.

use super::{EDIT, ORIGIN, PICTURES, purpose_of};
use crate::urp::{
    FileScope, Kind, Media, MediaUse, Message, Modality, Native, Node, OpaqueLevel, Reader,
    Request, Role, Slot, Source, Transcript,
    codec::images::answer::untouched,
    codec::images::form::{self, FormField},
    codec::images::{Operation, options, picture},
    codec::value::{Object, Put, boolean, filled, signed, string, token},
    codec::{Malformed, opaque},
};
use serde_json::Value;

/// The model behind an edit that names none.
const DEFAULT_EDIT_MODEL: &str = "gpt-image-2.5-sunburst";

/// The endpoint decides the operation, because the bodies look alike.
pub fn decode_request(body: Value, operation: Operation) -> Result<Request, Malformed> {
    let Value::Object(body) = body else {
        return Err(Malformed::new("body must be object"));
    };
    match operation {
        Operation::Generation => read(Reader::new(body), None),
        Operation::Edit => read(open_edit(body), Some(Vec::new())),
    }
}

/// Reads an edit that came as a form.
pub fn decode_form(fields: Vec<FormField>) -> Result<Request, Malformed> {
    let (body, files) = form::split(fields);
    let mut reader = open_edit(body);
    let _ = reader.list(form::ORDER, |name| {
        token(name).map(|(_, spelling)| ((), Slot::Typed(spelling)))
    });
    read(reader, Some(files))
}

fn open_edit(mut body: Object) -> Reader {
    body.put(EDIT, true);
    let mut reader = Reader::new(body);
    let _ = reader.take(EDIT, boolean);
    reader
}

/// Reads a generation, or an edit with these files.
fn read(mut reader: Reader, files: Option<Vec<Node>>) -> Result<Request, Malformed> {
    let default = || files.is_some().then(|| DEFAULT_EDIT_MODEL.to_owned());
    let model = reader
        .take("model", filled)
        .or_else(default)
        .ok_or_else(|| Malformed::new("missing model"))?;
    let prompt = reader.take("prompt", filled);
    let prompt = prompt.map(|text| Node::text(Role::User, text));
    let files = files.into_iter().flatten();
    let mut nodes: Vec<Node> = prompt.into_iter().chain(files).collect();
    nodes.extend(pictures(&mut reader));
    let mut input = Transcript::default();
    if !nodes.is_empty() {
        let id = input.open(Message::default());
        nodes.iter_mut().for_each(|node| node.msg = Some(id));
        input.nodes = nodes;
    }
    Ok(Request {
        model,
        input,
        stream: reader.take("stream", boolean),
        seed: reader.take("seed", signed),
        user: reader.take("user", string),
        safety_identifier: reader.take("safety_identifier", string),
        output_modalities: vec![Modality::Image],
        image_generation: Some(options::read(&mut reader)),
        native: Some(Native::new(ORIGIN, reader.finish())),
        ..Request::default()
    })
}

/// Reads every picture of a JSON body. An empty or absent member stays in the layout.
fn pictures(reader: &mut Reader) -> Vec<Node> {
    let list = reader.take("images", |value| match value {
        Value::Array(items) if !items.is_empty() => Ok(items),
        other => Err(other),
    });
    let mut several = reader.peek("images").is_some_and(|value| !value.is_null());
    several |= list.is_some();
    let mut nodes: Vec<Node> = list
        .into_iter()
        .flatten()
        .map(|value| reference("images", value))
        .collect();
    for name in &PICTURES[1..] {
        let value = reader.take(name, |value| match value {
            Value::Null => Err(value),
            other => Ok(other),
        });
        let Some(value) = value else { continue };
        nodes.push(match *name {
            // The provider reports a request with both.
            "image" if several => keep(name, value),
            name => reference(name, value),
        });
    }
    nodes
}

fn keep(name: &str, value: Value) -> Node {
    opaque(ORIGIN, Role::User, OpaqueLevel::Part, name, value)
}

fn reference(name: &str, value: Value) -> Node {
    let Value::Object(object) = value else {
        return keep(name, value);
    };
    let mut reader = Reader::new(object);
    let Some((source, media_type)) = source(&mut reader) else {
        return keep(name, untouched(reader));
    };
    let media = Media {
        media_type,
        purpose: purpose_of(name).unwrap_or(MediaUse::Content),
        ..picture::media(source)
    };
    Node::new(Role::User, Kind::Media(Box::new(media))).with_native(ORIGIN, reader.finish())
}

/// The names that providers give to an address.
pub(super) const ADDRESSES: [&str; 2] = ["image_url", "url"];

/// `None` leaves the reader untouched.
fn source(reader: &mut Reader) -> Option<(Source, Option<String>)> {
    let [first, second] = ADDRESSES;
    let mut given = [first, second, "file_id"]
        .into_iter()
        .filter(|name| reader.peek(name).is_some_and(|value| !value.is_null()));
    let name = given.next()?;
    // The provider reports a reference with two sources, or with none.
    if given.next().is_some() {
        return None;
    }
    if name != "file_id" {
        return reader.take(name, picture::address);
    }
    let id = reader.take(name, filled)?;
    let scope = FileScope::new(ORIGIN);
    Some((Source::File { id, scope }, None))
}
