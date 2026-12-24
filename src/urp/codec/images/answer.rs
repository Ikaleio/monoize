//! Reads a complete response of OpenAI or OpenRouter.

use super::{picture, usage};
use crate::urp::{
    ApiError, End, FinishReason, Generated, Head, Kind, Native, Node, OpaqueLevel, Protocol,
    Reader, Response, Role, Slot, Spelling, Status, Transcript,
    codec::value::{Object, filled, signed},
    codec::{Malformed, failure, opaque, openai},
};
use serde_json::Value;

pub(super) fn decode(origin: Protocol, body: Value) -> Result<Response, Malformed> {
    let Value::Object(body) = body else {
        return Err(Malformed::new("image response must be object"));
    };
    let mut reader = Reader::new(body);
    if reader.peek("error").is_some_and(Value::is_object) {
        return Ok(failure(origin, reader));
    }
    if !reader.peek("data").is_some_and(Value::is_array) {
        return Err(Malformed::new("missing data array in image response"));
    }
    let format = reader.peek("output_format").and_then(Value::as_str);
    let format = format.map(str::to_owned);
    let items = reader.take("data", |value| match value {
        Value::Array(items) if !items.is_empty() => Ok(items),
        other => Err(other),
    });
    let read = |item| read_item(origin, item, format.as_deref());
    let mut nodes: Vec<Node> = items.unwrap_or_default().into_iter().map(read).collect();
    share_facts(&mut reader, &mut nodes);
    let mut end = End::new(Status::Completed);
    end.finish = Some(FinishReason::Stop);
    end.usage = reader.take("usage", |value| usage::read(origin, value));
    Ok(Response {
        head: read_head(origin, reader),
        output: Transcript {
            messages: Vec::new(),
            nodes,
        },
        end,
    })
}

fn read_item(origin: Protocol, item: Value, format: Option<&str>) -> Node {
    let keep = |body| opaque(origin, Role::Assistant, OpaqueLevel::Part, "data", body);
    let Value::Object(object) = item else {
        return keep(item);
    };
    let mut reader = Reader::new(object);
    match picture::read_image(&mut reader, format) {
        Some(node) => node.with_native(origin, reader.finish()),
        None => keep(reader.into_object().map_or(Value::Null, Value::Object)),
    }
}

/// Moves what the answer says about all of its images into each of them. The run that wrote an SVG
/// is billed once, so only the first image has it.
fn share_facts(reader: &mut Reader, nodes: &mut [Node]) {
    let mut images = nodes
        .iter_mut()
        .filter_map(|node| match &mut node.kind {
            Kind::Media(media) => media.generated.as_mut(),
            _ => None,
        })
        .peekable();
    if images.peek().is_none() {
        return;
    }
    let mut facts = picture::read_facts(reader);
    for image in images {
        *image = Generated {
            revised_prompt: image.revised_prompt.take(),
            svg_usage: facts.svg_usage.take(),
            ..facts.clone()
        };
    }
}

/// The names of the time that an answer was made, in a response and in a stream.
pub(super) const TIMES: [&str; 2] = ["created", "created_at"];

fn read_head(origin: Protocol, mut reader: Reader) -> Head {
    Head {
        model: reader.take("model", filled).unwrap_or_default(),
        created_at: TIMES.into_iter().find_map(|key| reader.take(key, signed)),
        native: Some(Native::new(origin, reader.finish())),
        ..Head::default()
    }
}

fn failure(origin: Protocol, mut reader: Reader) -> Response {
    let mut end = End::new(Status::Failed);
    end.error = reader.take("error", |value| read_error(origin, value));
    end.usage = reader.take("usage", |value| usage::read(origin, value));
    Response {
        head: read_head(origin, reader),
        output: Transcript::default(),
        end,
    }
}

pub(super) fn read_error(origin: Protocol, value: Value) -> Result<ApiError, Value> {
    match value {
        Value::Object(object) => Ok(openai::error(origin, Reader::new(object))),
        other => Err(other),
    }
}

pub(super) fn decode_error(origin: Protocol, body: Value) -> ApiError {
    failure::decode(origin, body, |value| {
        read_error(origin, value).map(|error| (error, Slot::Typed(Spelling::Plain)))
    })
}

/// The object that a reader holds, when nothing was taken yet.
pub(super) fn untouched(reader: Reader) -> Value {
    reader
        .into_object()
        .map_or(Value::Null, |object: Object| Value::Object(object))
}
