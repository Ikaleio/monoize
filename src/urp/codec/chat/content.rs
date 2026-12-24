//! Reads the parts of `content`, which requests and responses share.

use super::{ORIGIN, google_signature, marker};
use crate::media::bytes::infer_mime;
use crate::media::scope;
use crate::urp::{
    FileScope, Generated, Kind, Media, MediaUse, Medium, Native, Node, OpaqueLevel, Reader,
    Reasoning, ReasoningText, Refusal, Role, Slot, Source, Spelling, Text,
    codec::media::{base64, data_url, is_base64, medium_of, split_data_url},
    codec::opaque,
    codec::value::{Parsed, exactly, filled, is_filled, sealed, string, token},
};
use serde_json::Value;

/// Reads `content` into nodes. An empty content stays in the layout.
pub(super) fn content(value: Value, owner: &Role, nodes: &mut Vec<Node>) -> Parsed<Spelling> {
    match value {
        Value::Array(parts) if !parts.is_empty() => {
            nodes.extend(parts.into_iter().map(|value| part(value, owner)));
            Ok(Spelling::List)
        }
        Value::String(text) if !text.is_empty() => {
            nodes.push(Node::text(owner.clone(), text));
            Ok(Spelling::Plain)
        }
        Value::Null | Value::String(_) | Value::Array(_) => Err(value),
        other => {
            nodes.push(opaque(ORIGIN, owner.clone(), OpaqueLevel::Part, "", other));
            Ok(Spelling::Plain)
        }
    }
}

/// Reads one part of a message or a tool result of the role `owner`.
pub(super) fn part(value: Value, owner: &Role) -> Node {
    let name = value.get("type").and_then(Value::as_str);
    let name = name.unwrap_or_default().to_owned();
    let Value::Object(object) = value else {
        return opaque(ORIGIN, owner.clone(), OpaqueLevel::Part, &name, value);
    };
    let mut reader = Reader::new(object);
    let Some(kind) = kind(&name, owner, &mut reader) else {
        let body = reader.into_object().map_or(Value::Null, Value::Object);
        let mut node = opaque(ORIGIN, owner.clone(), OpaqueLevel::Part, &name, body);
        if let Kind::Opaque(opaque) = &mut node.kind {
            // Mistral numbers the search results that the text before it used.
            opaque.notice = name == "reference";
        }
        return node;
    };
    let _ = reader.take_spelled("type", token);
    let cache = marker(&mut reader);
    let signature = match kind {
        Kind::Media(_) => google_signature(&mut reader),
        _ => None,
    };
    let mut node = Node::new(owner.clone(), kind).with_native(ORIGIN, reader.finish());
    node.cache = cache;
    node.signature = signature;
    node
}

/// `None` leaves the reader untouched.
fn kind(name: &str, owner: &Role, reader: &mut Reader) -> Option<Kind> {
    let assistant = *owner == Role::Assistant;
    Some(match name {
        "text" | "input_text" | "output_text" => Kind::Text(Text {
            text: reader.take("text", string)?,
            ..Text::default()
        }),
        "refusal" if assistant => Kind::Refusal(Refusal {
            text: reader.take("refusal", string)?,
            logprobs: Vec::new(),
        }),
        "thinking" if assistant => Kind::Reasoning(thinking(reader)?),
        "image_url" => address(Medium::Image, name, reader)?.into_kind(assistant),
        "video_url" => address(Medium::Video, name, reader)?.into_kind(assistant),
        "document_url" => {
            let mut file = address(Medium::Document, name, reader)?;
            file.filename = reader.take("document_name", string);
            file.into_kind(assistant)
        }
        "input_audio" => audio(reader)?.into_kind(assistant),
        "file" => file(reader)?.into_kind(assistant),
        _ => return None,
    })
}

/// A Mistral thought, which is a list of text parts.
fn thinking(reader: &mut Reader) -> Option<Reasoning> {
    let readable = reader.peek("thinking")?.as_array()?.iter().all(|part| {
        part.get("type").is_some_and(|kind| kind == "text")
            && part.get("text").is_some_and(Value::is_string)
    });
    if !readable {
        return None;
    }
    let text = reader.list("thinking", |value| {
        let Value::Object(object) = value else {
            return Err(value);
        };
        let mut part = Reader::new(object);
        let _ = part.take("type", exactly("text"));
        let text = part.take("text", string).unwrap_or_default();
        let native = Some(Native::new(ORIGIN, part.finish()));
        Ok((ReasoningText { text, native }, Slot::Typed(Spelling::Plain)))
    });
    Some(Reasoning {
        text: text?,
        sealed: reader.take("signature", sealed(ORIGIN)),
        ..Reasoning::default()
    })
}

/// The members of [`Media`] that a part can fill.
struct Found {
    medium: Medium,
    source: Source,
    media_type: Option<String>,
    filename: Option<String>,
    detail: Option<String>,
}

impl Found {
    fn new(medium: Medium, (source, media_type): (Source, Option<String>)) -> Self {
        Self {
            medium,
            source,
            media_type,
            filename: None,
            detail: None,
        }
    }

    fn into_kind(self, assistant: bool) -> Kind {
        let Self {
            medium,
            source,
            media_type,
            filename,
            detail,
        } = self;
        Kind::Media(Box::new(Media {
            medium,
            source,
            media_type,
            filename,
            title: None,
            context: None,
            detail,
            purpose: MediaUse::Content,
            generated: assistant.then(Generated::default),
            thought: false,
        }))
    }
}

/// Reads an address, alone or in an object with a `url`.
fn address(medium: Medium, key: &str, reader: &mut Reader) -> Option<Found> {
    reader.take_slot(key, |value| match value {
        Value::Object(object) => {
            let mut inner = Reader::new(object);
            let Some(found) = inner.take("url", source) else {
                return Err(inner.into_object().map_or(Value::Null, Value::Object));
            };
            let mut found = Found::new(medium, found);
            found.detail = inner.take("detail", string);
            Ok((found, Slot::Object(inner.finish())))
        }
        bare => source(bare).map(|found| (Found::new(medium, found), Slot::Typed(Spelling::Plain))),
    })
}

fn source(value: Value) -> Parsed<(Source, Option<String>)> {
    match split_data_url(filled(value)?) {
        Ok((media_type, data)) => Ok((Source::Inline { data }, media_type)),
        Err(url) if url.starts_with("data:") => Err(Value::String(url)),
        Err(url) if let Some(scope) = scope::of_address(&url) => {
            Ok((Source::File { id: url, scope }, None))
        }
        Err(url) if url.starts_with("http://") || url.starts_with("https://") => {
            Ok((Source::Url { url }, None))
        }
        // Such as `ms://…`, which only the provider can open.
        Err(url) => Ok((stored(url), None)),
    }
}

fn stored(id: String) -> Source {
    Source::File {
        id,
        scope: FileScope::new(ORIGIN),
    }
}

/// The media type behind an audio format.
pub(super) fn audio_type(format: &str) -> String {
    match format {
        "mp3" => "audio/mpeg".to_owned(),
        format => format!("audio/{format}"),
    }
}

fn audio(reader: &mut Reader) -> Option<Found> {
    let data = reader.peek("input_audio")?.get("data")?.as_str()?;
    if !is_base64(data) && !data.starts_with("data:") && !data.starts_with("http") {
        return None;
    }
    reader
        .object("input_audio", |audio| {
            let (source, named) = audio.take_spelled("data", audio_data)?;
            let media_type = audio.take_spelled("format", |format| {
                token(format).map(|(name, spelling)| (audio_type(&name), spelling))
            });
            Some(Found::new(Medium::Audio, (source, media_type.or(named))))
        })
        .flatten()
}

/// Reads bare Base64, or the data URL and the address that Qwen also takes. The start of a data URL
/// is its spelling.
fn audio_data(value: Value) -> Parsed<((Source, Option<String>), Spelling)> {
    if value.as_str().is_some_and(is_base64) {
        let (data, spelling) = base64(value)?;
        return Ok(((Source::Inline { data }, None), spelling));
    }
    let found = source(value)?;
    let spelling = match &found.1 {
        Some(media_type) => Spelling::Token(data_url(Some(media_type), String::new())),
        None => Spelling::Plain,
    };
    Ok((found, spelling))
}

/// Reads a file, which DeepSeek writes without the inner object.
fn file(reader: &mut Reader) -> Option<Found> {
    match reader.peek("file") {
        Some(inner) => {
            let known = |key: &str| is_filled(inner.get(key));
            if !["file_data", "file_id", "file_url"].into_iter().any(known) {
                return None;
            }
            reader.take_slot("file", |value| {
                let Value::Object(object) = value else {
                    return Err(value);
                };
                let mut inner = Reader::new(object);
                match read_file(&mut inner) {
                    Some(found) => Ok((found, Slot::Object(inner.finish()))),
                    None => Err(inner.into_object().map_or(Value::Null, Value::Object)),
                }
            })
        }
        None => read_file(reader),
    }
}

/// `None` leaves the reader untouched.
fn read_file(reader: &mut Reader) -> Option<Found> {
    let data = reader.take_spelled("file_data", file_data);
    let data = data.map(|(source, named)| {
        let name = reader.peek("filename").and_then(Value::as_str);
        // Bytes without a data URL around them only show their type themselves.
        let media_type = named.or_else(|| match &source {
            Source::Inline { data } => infer_mime(data, name).map(str::to_owned),
            _ => None,
        });
        (source, media_type)
    });
    let found = data
        .or_else(|| reader.take("file_url", source))
        .or_else(|| Some((stored(reader.take("file_id", filled)?), None)))?;
    let medium = found.1.as_deref().map_or(Medium::Document, medium_of);
    let mut found = Found::new(medium, found);
    found.filename = reader.take("filename", string);
    Some(found)
}

/// The spelling of file data that is Base64 without a data URL around it.
const BARE: Spelling = Spelling::Base64 {
    url_safe: false,
    padded: true,
};

fn file_data(value: Value) -> Parsed<((Source, Option<String>), Spelling)> {
    if !value.as_str().is_some_and(is_base64) {
        return source(value).map(|found| (found, Spelling::Plain));
    }
    let (data, spelling) = base64(value)?;
    let spelling = match spelling {
        Spelling::Plain => BARE,
        spelling => spelling,
    };
    Ok(((Source::Inline { data }, None), spelling))
}
