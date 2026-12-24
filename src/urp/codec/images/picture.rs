//! Pictures of a request, and images of an answer.

use super::ask::{name_of, unsupported};
use crate::media::bytes::infer_mime;
use crate::urp::{
    Generated, Kind, Layout, Media, MediaUse, Medium, Node, Protocol, Reader, Role, Source,
    Spelling, TokenCounts, Unsupported, UsageIteration,
    codec::media::{base64, data_url, split_data_url, write_base64},
    codec::usage::{self, Group},
    codec::value::{Object, Parsed, Put, filled, is_filled},
};
use serde_json::{Map, Value};

pub(super) fn media(source: Source) -> Media {
    Media {
        medium: Medium::Image,
        source,
        media_type: None,
        filename: None,
        title: None,
        context: None,
        detail: None,
        purpose: MediaUse::Content,
        generated: None,
        thought: false,
    }
}

/// Reads an address, which can hold the bytes themselves.
pub(super) fn address(value: Value) -> Parsed<(Source, Option<String>)> {
    match split_data_url(filled(value)?) {
        Ok((media_type, data)) => Ok((Source::Inline { data }, media_type)),
        Err(url) if url.starts_with("data:") => Err(Value::String(url)),
        Err(url) => Ok((Source::Url { url }, None)),
    }
}

/// The address of a picture, for a provider that has no file of ours.
pub(super) fn write_address(node: Node, target: Protocol) -> Result<String, Unsupported> {
    let Kind::Media(media) = node.kind else {
        return Err(unsupported(target, "a native part"));
    };
    let what = name_of(&media);
    let Media {
        medium: _,
        source,
        media_type,
        // An image model gets the picture and nothing about it.
        filename: _,
        title: _,
        context: _,
        detail: _,
        purpose: _,
        generated: _,
        thought: _,
    } = *media;
    match source {
        Source::Url { url } => Ok(url),
        Source::Inline { data } if media_type.is_some() => {
            Ok(data_url(media_type.as_deref(), data))
        }
        Source::Inline { .. } => Err(unsupported(target, "media of an unknown type")),
        Source::File { .. } | Source::Text { .. } | Source::Blocks { .. } => {
            Err(unsupported(target, what))
        }
    }
}

/// The names that providers give to the bytes and to the type of an image.
const BYTES: [&str; 2] = ["b64_json", "result"];
const TYPES: [&str; 2] = ["media_type", "mime_type"];

const FORMATS: [(&str, &str); 7] = [
    ("png", "image/png"),
    ("jpeg", "image/jpeg"),
    ("jpg", "image/jpeg"),
    ("webp", "image/webp"),
    ("gif", "image/gif"),
    ("svg", "image/svg+xml"),
    ("jxl", "image/jxl"),
];

fn type_of(format: &str) -> Option<String> {
    let known = FORMATS.iter().find(|(name, _)| *name == format);
    known.map(|(_, media_type)| (*media_type).to_owned())
}

pub(super) fn format_of(media_type: &str) -> Option<&'static str> {
    let known = FORMATS.iter().find(|(_, name)| *name == media_type);
    known.map(|(format, _)| *format)
}

/// Some providers add parameters, or write `image/jpg`.
fn plain_type(name: &str) -> String {
    let name = name.split(';').next().unwrap_or(name).trim();
    match name.to_ascii_lowercase() {
        name if name == "image/jpg" => "image/jpeg".to_owned(),
        name => name,
    }
}

/// Reads an image of an answer, whose format the answer may tell elsewhere. `None` leaves the
/// reader untouched.
pub(super) fn read_image(reader: &mut Reader, format: Option<&str>) -> Option<Node> {
    let given = |keys: &[&'static str]| {
        let mut keys = keys.iter().copied();
        keys.find(|key| is_filled(reader.peek(key)))
    };
    let (source, own_type) = match given(&BYTES) {
        Some(key) => {
            let data = reader.take_spelled(key, base64)?;
            (Source::Inline { data }, None)
        }
        None => reader.take("url", address)?,
    };
    let named = given_type(reader);
    let by_format = || type_of(format?);
    let by_bytes = || match &source {
        Source::Inline { data } => infer_mime(data, None).map(str::to_owned),
        _ => None,
    };
    let media_type = named.or(own_type).or_else(by_format).or_else(by_bytes);
    let generated = Generated {
        revised_prompt: reader.take("revised_prompt", filled),
        ..Generated::default()
    };
    Some(Node::new(
        Role::Assistant,
        Kind::Media(Box::new(Media {
            media_type,
            generated: Some(generated),
            ..media(source)
        })),
    ))
}

fn given_type(reader: &mut Reader) -> Option<String> {
    TYPES.into_iter().find_map(|key| {
        reader.take_spelled(key, |value| {
            filled(value).map(|name| (plain_type(&name), Spelling::Token(name)))
        })
    })
}

/// An image as the client gets it.
pub(super) struct Shown {
    /// The members of the image itself.
    pub item: Object,
    /// Members that hold for all images of an answer.
    pub facts: Object,
    pub svg_usage: Option<Value>,
}

/// Whether an answer of the Images API can hold the media.
pub(super) fn is_shown(media: &Media) -> bool {
    media.medium == Medium::Image
        && !media.thought
        && matches!(media.source, Source::Inline { .. } | Source::Url { .. })
}

/// Writes an image. `layout` is that of the native object which holds it. `None` for media that the
/// client cannot get.
pub(super) fn show(media: Media, layout: &Layout) -> Option<Shown> {
    if !is_shown(&media) {
        return None;
    }
    let Media {
        medium: _,
        source,
        media_type,
        // An answer has none of these.
        filename: _,
        title: _,
        context: _,
        detail: _,
        purpose: _,
        generated,
        thought: _,
    } = media;
    let mut item = Map::new();
    match source {
        Source::Inline { data } if layout.is_typed("url") => {
            item.put("url", data_url(media_type.as_deref(), data));
        }
        Source::Inline { data } => {
            let key = layout.name_of(&BYTES).unwrap_or(BYTES[0]);
            item.put(key, write_base64(data, layout.spelling(key)));
        }
        Source::Url { url } => item.put("url", url),
        Source::File { .. } | Source::Text { .. } | Source::Blocks { .. } => return None,
    }
    if let Some(media_type) = &media_type
        && let Some(key) = TYPES.into_iter().find(|key| layout.is_typed(key))
    {
        let token = layout.token(key, |name| plain_type(name) == *media_type);
        item.put(key, token.unwrap_or(media_type));
    }
    let Generated {
        // The client knows the model that it asked for.
        model: _,
        revised_prompt,
        size,
        quality,
        background,
        output_format,
        transcript: _,
        expires_at: _,
        svg_usage,
    } = generated.unwrap_or_default();
    item.put_some("revised_prompt", revised_prompt);
    let mut facts = Map::new();
    facts.put_some("size", size);
    facts.put_some("quality", quality);
    facts.put_some("background", background);
    facts.put_some("output_format", output_format);
    if layout.is_empty() && !facts.contains_key("output_format") {
        facts.put_some("output_format", media_type.as_deref().and_then(format_of));
    }
    Some(Shown {
        item,
        facts,
        svg_usage: svg_usage.map(|run| write_svg_usage(*run)),
    })
}

/// Reads what an answer says about its images.
pub(super) fn read_facts(reader: &mut Reader) -> Generated {
    let named = reader.peek("svg_usage").and_then(|run| run.get("model"));
    let svg_usage = is_filled(named).then(|| reader.object("svg_usage", read_svg_usage));
    Generated {
        size: reader.take("size", filled),
        quality: reader.take("quality", filled),
        background: reader.take("background", filled),
        output_format: reader.take("output_format", filled),
        svg_usage: svg_usage.flatten().map(Box::new),
        ..Generated::default()
    }
}

const SVG_COUNTS: &[Group] = &[(
    "",
    &[
        ("input_tokens", |counts: &mut TokenCounts| &mut counts.input),
        ("output_tokens", |counts| &mut counts.output),
        ("reasoning_tokens", |counts| &mut counts.reasoning),
    ],
)];

fn read_svg_usage(reader: &mut Reader) -> UsageIteration {
    let counts = usage::read(SVG_COUNTS, reader);
    super::usage::take_total(reader, &counts);
    UsageIteration {
        name: "svg".to_owned(),
        model: reader.take("model", filled),
        counts,
        native: None,
    }
}

fn write_svg_usage(run: UsageIteration) -> Value {
    let UsageIteration {
        name: _,
        model,
        counts,
        native: _,
    } = run;
    let mut object = usage::write(SVG_COUNTS, &counts, &Layout::default());
    object.put_some("total_tokens", super::usage::total(&counts));
    object.put_some("model", model);
    Value::Object(object)
}
