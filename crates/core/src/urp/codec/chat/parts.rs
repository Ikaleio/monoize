//! Writes the parts of `content`.

use super::content::audio_type;
use super::{Form, ORIGIN, is_aggregator, unsupported};
use crate::media::bytes::{essence, is_common_image};
use crate::media::scope::shares_files;
use crate::urp::{
    ChatDialect, Generated, Kind, Layout, Losses, Media, MediaUse, Medium, Owner, Reasoning,
    Source, Spelling, Unsupported,
    codec::media::{data_url, write_base64},
    codec::value::{Object, Put},
};
use serde_json::{Map, Value, json};

/// Where a part stands, which decides what the provider accepts there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Position {
    /// Where this protocol had it.
    Native,
    User,
    Answer,
    Instructions,
    ToolResult,
}

impl Position {
    /// The place of media in an answer to a client, which knows nothing but images there.
    pub fn answer(media: &Media, native: bool) -> Self {
        match native || media.medium == Medium::Image {
            true => Self::Native,
            false => Self::Answer,
        }
    }

    /// What the provider does not accept here.
    fn refused(self, medium: Medium, dialect: ChatDialect) -> Option<&'static str> {
        match self {
            Self::Native | Self::User => None,
            Self::Answer => Some("generated media"),
            Self::Instructions => Some("media in the instructions"),
            Self::ToolResult if dialect == ChatDialect::OpenRouter => None,
            Self::ToolResult if medium == Medium::Image && dialect != ChatDialect::OpenAi => None,
            Self::ToolResult => Some("media in a tool result"),
        }
    }
}

/// Writes a Mistral thought.
pub(super) fn thinking(reasoning: Reasoning, form: &Form<'_>, losses: &mut Losses) -> Object {
    let Reasoning {
        text,
        summary,
        sealed,
        logprobs: _,
        redacted: _,
        summary_is_thinking: _,
        continues: _,
    } = reasoning;
    if !summary.is_empty() {
        losses.add(Owner::Node, None, "reasoning.summary");
    }
    let parts = text.into_iter().map(|part| {
        let layout = part.native.and_then(|native| native.into_layout(ORIGIN));
        let mut object = Map::new();
        object.put("type", "text");
        object.put("text", part.text);
        Value::Object(layout.unwrap_or_default().fill(object))
    });
    let mut object = Map::new();
    object.put("type", "thinking");
    object.put("thinking", parts.collect::<Vec<_>>());
    match sealed {
        Some(sealed) if form.is_client() => {
            object.put_some(
                "signature",
                crate::urp::codec::seal::close(sealed, ORIGIN, form.issuer),
            );
        }
        Some(sealed) if sealed.origin == ORIGIN => object.put("signature", sealed.value),
        Some(_) => losses.add(Owner::Node, None, "reasoning.sealed"),
        None => {}
    }
    object
}

/// Writes an image as Markdown, which goes into the text around it.
pub(super) fn markdown(media: Media) -> Result<String, Unsupported> {
    let address = address(media.source, media.media_type.as_deref())?;
    let title = media.title.as_deref().unwrap_or("image");
    Ok(format!("![{title}]({address})"))
}

/// Writes generated speech, or the id of speech from an earlier answer.
pub(super) fn speech(media: Media, id: Option<String>) -> Result<Object, Unsupported> {
    let Generated {
        transcript,
        expires_at,
        ..
    } = media.generated.unwrap_or_default();
    let mut audio = Map::new();
    match media.source {
        Source::Inline { data } => {
            audio.put_some("id", id);
            audio.put("data", data);
        }
        Source::File { id, scope } if shares_files(scope.protocol, ORIGIN) => audio.put("id", id),
        _ => return Err(unsupported("generated audio")),
    }
    audio.put_some("transcript", transcript);
    audio.put_some("expires_at", expires_at);
    Ok(audio)
}

/// Writes media as one part. The text of a document becomes parts of its own. `object` holds the
/// members that a part can have besides its content.
pub(super) fn media(
    media: Media,
    layout: Layout,
    mut object: Object,
    position: Position,
    form: &Form<'_>,
) -> Result<Vec<Value>, Unsupported> {
    let Media {
        medium,
        source,
        media_type,
        filename,
        title,
        context,
        detail,
        purpose,
        generated: _,
        thought: _,
    } = media;
    if matches!(
        purpose,
        MediaUse::EditMask | MediaUse::EditMaskWhite | MediaUse::EditMarkup
    ) {
        return Err(unsupported("an edit mask"));
    }
    let known = layout.token("type", |name| match name {
        "image_url" => medium == Medium::Image,
        "video_url" => medium == Medium::Video,
        "document_url" => medium == Medium::Document,
        "input_audio" => medium == Medium::Audio,
        _ => true,
    });
    let kind = known.map(str::to_owned);
    let kind = kind.as_deref().unwrap_or(match medium {
        Medium::Image => "image_url",
        Medium::Video => "video_url",
        Medium::Audio => "input_audio",
        Medium::Document => "file",
    });
    let mut written = Vec::new();
    let prefix = |title: Option<String>, context: Option<String>| {
        let lines: Vec<String> = [title, context].into_iter().flatten().collect();
        (!lines.is_empty()).then(|| lines.join("\n") + "\n")
    };
    let filename = match source {
        Source::Text { text } => {
            let texts = prefix(title.or(filename), context)
                .into_iter()
                .chain([text]);
            written.extend(texts.map(|text| json!({"type": "text", "text": text})));
            return Ok(written);
        }
        Source::Blocks { blocks } => {
            let intro = prefix(title.or(filename), context);
            written.extend(intro.map(|text| json!({"type": "text", "text": text})));
            for node in blocks {
                match node.kind {
                    Kind::Text(text) => {
                        written.push(json!({"type": "text", "text": text.text}));
                    }
                    Kind::Media(inner) => {
                        let none = Layout::default();
                        written.extend(self::media(*inner, none, Map::new(), position, form)?);
                    }
                    _ => return Err(unsupported("a native item of another protocol")),
                }
            }
            return Ok(written);
        }
        _ => {
            let intro = prefix(None, context);
            written.extend(intro.map(|text| json!({"type": "text", "text": text})));
            filename.or(title)
        }
    };
    if let Some(what) = position.refused(medium, form.dialect) {
        return Err(unsupported(what));
    }
    let native = !layout.is_empty();
    match kind {
        "input_audio" => object.put(kind, audio(source, media_type, &layout)?),
        "file" => {
            let inner = layout.nested(kind).unwrap_or(&layout);
            let mut file = file(source, media_type, inner, form.dialect)?;
            file.put_some("filename", filename);
            // DeepSeek writes the members next to the type.
            if native && layout.nested(kind).is_none() {
                object.extend(file);
            } else {
                object.put(kind, file);
            }
        }
        _ => {
            if medium == Medium::Video && !native && !is_aggregator(form.dialect) {
                return Err(unsupported("a video"));
            }
            if medium == Medium::Image && !native {
                check_image(&source, media_type.as_deref())?;
            }
            let url = address(source, media_type.as_deref())?;
            if native && layout.nested(kind).is_none() {
                object.put(kind, url);
                object.put_some("document_name", filename.filter(|_| kind == "document_url"));
            } else {
                let mut inner = Map::new();
                inner.put("url", url);
                // Other protocols name the default.
                inner.put_some("detail", detail.filter(|detail| native || detail != "auto"));
                object.put(kind, inner);
            }
        }
    }
    object.put("type", kind);
    written.push(Value::Object(layout.fill(object)));
    Ok(written)
}

/// Every model that sees images reads these types only, and no part takes the id of a file.
fn check_image(source: &Source, media_type: Option<&str>) -> Result<(), Unsupported> {
    let known = match media_type {
        Some(media_type) => is_common_image(media_type),
        None => matches!(source, Source::Url { .. }),
    };
    if !known {
        return Err(unsupported("an image of this type"));
    }
    match source {
        Source::File { .. } => Err(unsupported("an image in a file store")),
        _ => Ok(()),
    }
}

fn address(source: Source, media_type: Option<&str>) -> Result<String, Unsupported> {
    match source {
        Source::Url { url } => Ok(url),
        Source::Inline { data } => Ok(data_url(media_type, data)),
        Source::File { id, scope } if shares_files(scope.protocol, ORIGIN) => Ok(id),
        Source::File { .. } => Err(unsupported("a file stored at another provider")),
        Source::Text { .. } | Source::Blocks { .. } => Err(unsupported("a document")),
    }
}

fn file(
    source: Source,
    media_type: Option<String>,
    layout: &Layout,
    dialect: ChatDialect,
) -> Result<Object, Unsupported> {
    let by_url = layout.is_typed("file_url");
    let native = by_url || layout.is_typed("file_data");
    let mut file = Map::new();
    match source {
        Source::Inline { data } => match layout.spelling("file_data") {
            Some(spelling @ Spelling::Base64 { .. }) => {
                file.put("file_data", write_base64(data, Some(spelling)));
            }
            None if media_type.is_none() => {
                return Err(unsupported("a file of an unknown type"));
            }
            _ => file.put("file_data", data_url(media_type.as_deref(), data)),
        },
        Source::Url { .. } if !native && dialect != ChatDialect::OpenRouter => {
            return Err(unsupported("a file behind an address"));
        }
        source @ Source::Url { .. } => {
            let key = if by_url { "file_url" } else { "file_data" };
            file.put(key, address(source, None)?);
        }
        source => file.put("file_id", address(source, None)?),
    }
    Ok(file)
}

fn audio(
    source: Source,
    media_type: Option<String>,
    layout: &Layout,
) -> Result<Object, Unsupported> {
    let inner = layout.nested("input_audio");
    let known = |name: &str| media_type.as_deref() == Some(audio_type(name).as_str());
    let data = match source {
        Source::Inline { data } => {
            let fits = |start: &str| {
                let name = start.strip_prefix("data:audio/");
                name.and_then(|name| name.strip_suffix(";base64,"))
                    .is_some_and(known)
            };
            match inner.and_then(|inner| inner.token("data", fits)) {
                Some(start) => format!("{start}{data}"),
                None => write_base64(data, inner.and_then(|inner| inner.spelling("data"))),
            }
        }
        Source::Url { url } if inner.is_some() => url,
        _ => return Err(unsupported("audio behind an address")),
    };
    let format = match inner.and_then(|inner| inner.token("format", known)) {
        Some(name) => Some(name.to_owned()),
        None => match media_type.as_deref().map(essence).as_deref() {
            Some("audio/wav" | "audio/x-wav" | "audio/wave") => Some("wav".to_owned()),
            Some("audio/mpeg" | "audio/mp3") => Some("mp3".to_owned()),
            None if inner.is_some() => None,
            _ => return Err(unsupported("audio other than WAV or MP3")),
        },
    };
    let mut audio = Map::new();
    audio.put("data", data);
    audio.put_some("format", format);
    Ok(audio)
}
