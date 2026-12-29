//! Writes a complete response, and the parts of it that a stream repeats.

use super::{ORIGIN, operation};
use crate::urp::{
    ApiError, End, Head, Kind, Layout, Losses, Node, Owner, Protocol, Refusal, Response, Shared,
    Source, Status, Text, Transcript, Unsupported, Usage,
    codec::failure::{self, BAD_GATEWAY},
    codec::images::answer::TIMES,
    codec::images::ask::unsupported,
    codec::images::picture::{Shown, is_shown, show},
    codec::images::{Operation, usage},
    codec::value::{Object, Put},
    codec::{Client, openai},
};
use serde_json::{Map, Value};
use std::io::{Cursor, Read};

/// What the client asked for, which an answer of another protocol does not repeat.
#[derive(Debug)]
pub(super) struct Asked {
    pub operation: Operation,
    model: String,
    facts: Object,
}

/// What an answer says about all of its images.
const FACTS: [&str; 4] = ["size", "quality", "background", "output_format"];

impl Asked {
    pub fn of(client: &Client<'_>) -> Self {
        let options = client.request.image_generation.as_ref();
        let mut facts = options
            .map(|options| options.to_object())
            .unwrap_or_default();
        facts.retain(|name, value| FACTS.contains(&name.as_str()) && value != "auto");
        Self {
            operation: operation(client.request),
            model: client.model.to_owned(),
            facts,
        }
    }

    /// Adds what the provider did not say.
    pub fn complete(&self, facts: &mut Object) {
        for (name, value) in &self.facts {
            if !facts.contains_key(name) {
                facts.insert(name.clone(), value.clone());
            }
        }
    }

    /// A resolution bucket and an aspect ratio don't promise exact pixel dimensions. Never
    /// report the requested size or quality as a property of a raster generated this way.
    pub fn observe(&mut self, node: &Node) {
        let Kind::Media(media) = &node.kind else {
            return;
        };
        if node.layout(Protocol::Gemini).is_none() || !is_shown(media) {
            return;
        }
        self.facts.shift_remove("quality");
        self.facts.shift_remove("size");
        if let Source::Inline { data } = &media.source
            && let Some((width, height)) = dimensions(data)
        {
            self.facts.put("size", format!("{width}x{height}"));
        }
    }

    pub fn write_usage(&self, usage: Usage) -> Option<Value> {
        usage::write(usage, self.operation == Operation::Generation)
    }

    /// Writes the model of a finished image, which a preview does not name. The protocol tells the
    /// snapshot that made the image, and any other model gets the name that the client asked for.
    pub fn write_model(&self, head: &Head, native: bool, object: &mut Object) {
        if !native {
            object.put("model", self.model.as_str());
        } else if !head.model.is_empty() {
            object.put("model", head.model.as_str());
        }
    }

    /// Writes the time. An object of this protocol gets it only where it had one.
    pub fn write_time(
        &self,
        head: &Head,
        time: &str,
        layout: Option<&Layout>,
        object: &mut Object,
    ) {
        let Head {
            id: _,
            model: _,
            requested_model: _,
            created_at,
            extra: _,
            native: _,
        } = head;
        let Some(layout) = layout else {
            object.put(time, created_at.unwrap_or_else(now));
            return;
        };
        if let Some(time) = TIMES.into_iter().find(|name| layout.is_typed(name)) {
            object.put_some(time, *created_at);
        }
    }
}

/// Read at most a header, including when the base64 data lives on disk.
fn dimensions(data: &str) -> Option<(u32, u32)> {
    let mut reader = crate::media::bytes::reader(data).ok()?;
    let mut header = [0; 24];
    reader.read_exact(&mut header).ok()?;
    if header.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") {
        let width = u32::from_be_bytes(header[16..20].try_into().ok()?);
        let height = u32::from_be_bytes(header[20..24].try_into().ok()?);
        return (width > 0 && height > 0).then_some((width, height));
    }
    if !header.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    let mut bytes = Vec::from(header);
    reader.take(64 * 1024).read_to_end(&mut bytes).ok()?;
    image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Jpeg)
        .into_dimensions()
        .ok()
}

fn now() -> i64 {
    jiff::Timestamp::now().as_second()
}

pub fn encode_response(
    response: Response,
    client: &Client<'_>,
    losses: &mut Losses,
) -> Result<Value, Unsupported> {
    let Response {
        mut head,
        output,
        end,
    } = response;
    let extra = std::mem::take(&mut head.extra);
    let layout = head
        .native
        .take()
        .and_then(|native| native.into_layout(ORIGIN));
    let mut object = Map::new();
    if let Some(error) = failure(&end) {
        object.put("error", write_error(error));
        return Ok(Value::Object(layout.unwrap_or_default().fill(object)));
    }
    let mut asked = Asked::of(client);
    let foreign = layout.is_none();
    let mut shared: Option<Object> = None;
    let mut images = Vec::new();
    let mut words = Words::default();
    for mut node in output.nodes.into_iter().map(Shared::into_inner) {
        words.add(&node.kind);
        asked.observe(&node);
        let own = node.take_layout(ORIGIN);
        let Shown {
            item,
            mut facts,
            svg_usage,
        } = match node.kind {
            Kind::Media(media) => match show(*media, &own) {
                Some(shown) => shown,
                None => {
                    losses.add(Owner::Node, None, "media");
                    continue;
                }
            },
            Kind::Opaque(opaque) if opaque.origin == ORIGIN => {
                images.push(opaque.body);
                continue;
            }
            kind => {
                lose(&kind, losses);
                continue;
            }
        };
        object.put_some("svg_usage", svg_usage);
        if foreign {
            asked.complete(&mut facts);
        }
        match &mut shared {
            // The protocol has one place for all images.
            Some(shared) => shared.retain(|name, value| facts.get(name) == Some(value)),
            None => shared = Some(facts),
        }
        images.push(Value::Object(own.fill(item)));
    }
    if images.is_empty() && foreign {
        // The gateway asks `missing_image` first, which repeats the words of the model.
        return Err(unsupported(ORIGIN, "an answer without an image"));
    }
    object.extend(shared.unwrap_or_default());
    if !images.is_empty() {
        images.iter_mut().for_each(|image| words.explain(image));
        object.put("data", images);
    }
    asked.write_model(&head, !foreign, &mut object);
    asked.write_time(&head, TIMES[0], layout.as_ref(), &mut object);
    let usage = end.usage.map(|usage| asked.write_usage(usage));
    if usage.as_ref().is_some_and(Option::is_none) {
        losses.add(Owner::Message, None, "usage");
    }
    object.put_some("usage", usage.flatten());
    let mut body = layout.unwrap_or_default().fill(object);
    body.extend(extra);
    Ok(Value::Object(body))
}

/// The error of an answer that has no image for the client. A chat model can refuse in words, and
/// the client only learns them from here.
pub fn missing_image(output: &Transcript) -> Option<ApiError> {
    let mut words = Words::default();
    for node in &output.nodes {
        match &node.kind {
            Kind::Media(media) if is_shown(media) => return None,
            kind => words.add(kind),
        }
    }
    Some(words.instead_of_image())
}

/// The error behind a response without an answer.
pub(super) fn failure(end: &End) -> Option<ApiError> {
    let reason = match end.status {
        Status::Failed => "the upstream response failed",
        Status::Cancelled => "the upstream response was cancelled",
        _ => return None,
    };
    let mut error = end.error.clone().unwrap_or_default();
    error.message.get_or_insert_with(|| reason.to_owned());
    Some(error)
}

pub(super) fn write_error(error: ApiError) -> Object {
    write_with_status(error).1
}

pub fn encode_error(error: ApiError) -> (u16, Value) {
    failure::encode(ORIGIN, error, write_with_status, |_| {})
}

fn write_with_status(mut error: ApiError) -> (u16, Object) {
    let Some(layout) = failure::take_layout(&mut error, ORIGIN) else {
        return openai::write_error(error);
    };
    let has_number = error.code.is_none() && layout.is_typed("code");
    let mut object = Map::new();
    object.put_some("message", error.message);
    object.put_some("type", error.class);
    object.put_some("code", error.status.filter(|_| has_number));
    object.put_some("code", error.code);
    object.put_some("param", error.param);
    (error.status.unwrap_or(BAD_GATEWAY), layout.fill(object))
}

fn lose(kind: &Kind, losses: &mut Losses) {
    // The words become the revised prompt.
    if !matches!(kind, Kind::Text(_) | Kind::Refusal(_) | Kind::Empty) {
        let shape = serde_json::to_value(kind.shape()).unwrap_or_default();
        losses.add(Owner::Node, None, shape.as_str().unwrap_or_default());
    }
}

/// What a chat model says next to its images.
#[derive(Debug, Default)]
pub(super) struct Words(String);

impl Words {
    pub fn add(&mut self, kind: &Kind) {
        if let Kind::Text(Text { text, .. }) | Kind::Refusal(Refusal { text, .. }) = kind {
            self.0.push_str(text);
        }
    }

    pub fn instead_of_image(&self) -> ApiError {
        let mut message = "the upstream response has no image".to_owned();
        let words = self.0.trim();
        if !words.is_empty() {
            message.push_str(": ");
            message.push_str(words);
        }
        ApiError {
            status: Some(502),
            code: Some("upstream_error".to_owned()),
            message: Some(message),
            ..ApiError::default()
        }
    }

    /// Puts the words into the only member that can hold them.
    pub fn explain(&self, image: &mut Value) {
        if let Value::Object(image) = image
            && !self.0.trim().is_empty()
        {
            let words = || self.0.as_str().into();
            image.entry("revised_prompt").or_insert_with(words);
        }
    }
}
