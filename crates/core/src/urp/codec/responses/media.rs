//! Media parts, generated images and generated speech.

use super::{ORIGIN, typed, unsupported};
use crate::media::bytes::{infer_mime, is_common_image};
use crate::media::scope;
use crate::urp::{
    FileScope, Generated, Layout, Media, MediaUse, Medium, Reader, Slot, Source, Spelling,
    TokenCounts, Unsupported, UsageIteration,
    codec::media::{base64, data_url, split_data_url, write_base64},
    codec::usage::{self, Group},
    codec::value::{Object, Parsed, Put, filled, is_filled, signed, string, unsigned},
};
use serde_json::Value;

/// The members of an input part that can name its source: an address, the bytes, a stored file.
struct Carrier {
    part: &'static str,
    medium: Medium,
    address: Option<&'static str>,
    bytes: &'static str,
}

const CARRIERS: [Carrier; 4] = [
    Carrier {
        part: "input_image",
        medium: Medium::Image,
        address: Some("image_url"),
        bytes: "image_url",
    },
    Carrier {
        part: "input_file",
        medium: Medium::Document,
        address: Some("file_url"),
        bytes: "file_data",
    },
    Carrier {
        part: "input_audio",
        medium: Medium::Audio,
        address: Some("audio_url"),
        bytes: "audio_url",
    },
    Carrier {
        part: "input_video_reference",
        medium: Medium::Video,
        address: None,
        bytes: "video_id",
    },
];

/// Raw Base64 in a member that usually holds a data URL.
const RAW: Spelling = Spelling::Base64 {
    url_safe: false,
    padded: true,
};

/// Reads an input part. `None` leaves the reader untouched.
pub(super) fn read_input(part: &str, reader: &mut Reader) -> Option<Media> {
    let carrier = CARRIERS.iter().find(|carrier| carrier.part == part)?;
    let (source, media_type) = read_source(carrier, reader)?;
    let media_type = match carrier.medium {
        Medium::Audio => audio_format(reader, media_type),
        _ => media_type,
    };
    Some(Media {
        // Only a file has a name.
        filename: (carrier.medium == Medium::Document)
            .then(|| reader.take("filename", string))
            .flatten(),
        detail: reader.take("detail", filled),
        ..media(carrier.medium, source, media_type)
    })
}

fn media(medium: Medium, source: Source, media_type: Option<String>) -> Media {
    Media {
        medium,
        source,
        media_type,
        filename: None,
        title: None,
        context: None,
        detail: None,
        purpose: MediaUse::Content,
        generated: None,
        thought: false,
    }
}

fn read_source(carrier: &Carrier, reader: &mut Reader) -> Option<(Source, Option<String>)> {
    let given = |key: &str| reader.peek(key).is_some_and(|value| !value.is_null());
    let keys = [carrier.address.unwrap_or(carrier.bytes), "file_id"];
    let several = keys.iter().filter(|key| given(key)).count()
        + usize::from(carrier.medium == Medium::Document && given("file_data"));
    // The provider reports a part with two sources, or with none.
    if several != 1 {
        return None;
    }
    if given("file_id") {
        let id = reader.take("file_id", filled)?;
        let scope = FileScope::new(ORIGIN);
        return Some((Source::File { id, scope }, None));
    }
    if given("file_data") {
        return reader.take_spelled("file_data", |value| {
            let raw = !value.as_str().is_some_and(|text| text.starts_with("data:"));
            if raw {
                let (data, spelling) = base64(value)?;
                let spelling = if spelling == Spelling::Plain {
                    RAW
                } else {
                    spelling
                };
                return Ok(((Source::Inline { data }, None), spelling));
            }
            address(value).map(|source| (source, Spelling::Plain))
        });
    }
    reader.take(carrier.address?, address)
}

fn address(value: Value) -> Parsed<(Source, Option<String>)> {
    match split_data_url(filled(value)?) {
        Ok((media_type, data)) => Ok((Source::Inline { data }, media_type)),
        Err(url) if url.starts_with("data:") => Err(Value::String(url)),
        Err(url) => Ok((
            match scope::of_address(&url) {
                Some(scope) => Source::File { id: url, scope },
                None => Source::Url { url },
            },
            None,
        )),
    }
}

/// Joins the `format` of a recording with the type in its data URL, unless they disagree.
fn audio_format(reader: &mut Reader, media_type: Option<String>) -> Option<String> {
    let named = reader
        .peek("format")
        .and_then(|format| format.get("type")?.as_str())
        .is_some_and(|name| {
            !name.is_empty() && media_type.as_deref().is_none_or(|known| known == name)
        });
    if !named {
        return media_type;
    }
    let format = reader.object("format", |format| {
        let mut media_type = format.take("type", filled).unwrap_or_default();
        if let Some(rate) = format.take("sample_rate", unsigned) {
            media_type.push_str(&format!(";rate={rate}"));
        }
        media_type
    });
    format.or(media_type)
}

/// Writes an input part.
pub(super) fn write_input(
    media: Media,
    layout: &Layout,
    native: bool,
) -> Result<Object, Unsupported> {
    let Media {
        medium,
        source,
        media_type,
        mut filename,
        title,
        // The caller writes it as a text of its own.
        context: _,
        detail,
        // Only the image tool tells an image to edit from any other.
        purpose: _,
        generated: _,
        thought: _,
    } = media;
    let carrier = CARRIERS
        .iter()
        .find(|carrier| carrier.medium == medium)
        .filter(|carrier| native || carrier.medium != Medium::Video)
        .ok_or_else(|| unsupported("a video"))?;
    if let (Medium::Image, false, Some(name)) = (medium, native, &media_type)
        && !is_common_image(name)
    {
        return Err(unsupported("an image of this type"));
    }
    let mut object = typed(carrier.part);
    let (media_type, rate) = match medium {
        Medium::Audio if native && layout.nested("format").is_none() => (media_type, None),
        Medium::Audio => split_audio_type(media_type, native)?,
        _ => (media_type, None),
    };
    let stored = matches!(source, Source::File { .. });
    let format = (medium == Medium::Audio)
        .then(|| write_format(media_type.as_deref(), rate, layout, stored))
        .flatten();
    match source {
        Source::Url { url } => match carrier.address {
            Some(address) => object.put(address, url),
            None => return Err(unsupported("the address of a video")),
        },
        Source::Inline { data } => {
            if medium == Medium::Video {
                return Err(unsupported("a video"));
            }
            let spelling = layout.spelling(carrier.bytes);
            let value = match spelling {
                Some(Spelling::Base64 { .. }) => write_base64(data, spelling),
                _ => {
                    let media_type = match native {
                        true => media_type,
                        false => Some(known_type(media_type, &data, filename.as_deref())?),
                    };
                    if !native
                        && medium == Medium::Document
                        && filename.is_none()
                        && media_type.as_deref() == Some("application/pdf")
                    {
                        filename = Some(match title.as_ref() {
                            Some(title) if title.to_ascii_lowercase().ends_with(".pdf") => {
                                title.clone()
                            }
                            Some(title) => format!("{title}.pdf"),
                            None => "document.pdf".to_owned(),
                        });
                    }
                    data_url(media_type.as_deref(), data)
                }
            };
            object.put(carrier.bytes, value);
        }
        Source::File { id, scope } => {
            if !scope::shares_files(scope.protocol, ORIGIN) {
                return Err(unsupported("a file stored at another provider"));
            }
            object.put("file_id", id);
        }
        Source::Text { .. } | Source::Blocks { .. } => {
            return Err(unsupported("a document without a file"));
        }
    }
    object.put_some("format", format);
    if medium == Medium::Document {
        object.put_some("filename", filename.or(title));
    }
    match detail {
        Some(detail) if native || is_detail(&detail) => object.put("detail", detail),
        _ if !native && medium == Medium::Image => object.put("detail", "auto"),
        _ => {}
    }
    Ok(object)
}

/// A data URL has to name a type.
fn known_type(
    media_type: Option<String>,
    data: &str,
    filename: Option<&str>,
) -> Result<String, Unsupported> {
    media_type
        .or_else(|| infer_mime(data, filename).map(str::to_owned))
        .ok_or_else(|| unsupported("media of an unknown type"))
}

pub(super) fn is_detail(detail: &str) -> bool {
    matches!(detail, "low" | "high" | "auto" | "original")
}

/// Splits `audio/pcm;rate=24000`. The provider takes a few container types, by one name each.
fn split_audio_type(
    media_type: Option<String>,
    native: bool,
) -> Result<(Option<String>, Option<u64>), Unsupported> {
    let Some(media_type) = media_type else {
        return Ok((None, None));
    };
    let (name, parameters) = match media_type.split_once(';') {
        Some((name, parameters)) => (name.trim(), parameters),
        None => (media_type.as_str(), ""),
    };
    let rate = parameters
        .split(';')
        .find_map(|parameter| parameter.trim().strip_prefix("rate=")?.parse().ok());
    if native {
        return Ok((Some(name.to_owned()), rate));
    }
    let name = match name {
        "audio/wav" | "audio/x-wav" => "audio/wav",
        "audio/mpeg" | "audio/mp3" => "audio/mpeg",
        "audio/mp4" | "audio/m4a" => "audio/mp4",
        "audio/ogg" => "audio/ogg",
        "audio/webm" => "audio/webm",
        "audio/pcm" | "audio/L16" if rate.is_some() => "audio/pcm",
        _ => return Err(unsupported("a recording of this type")),
    };
    Ok((Some(name.to_owned()), rate.filter(|_| name == "audio/pcm")))
}

/// A data URL already names its type, so `format` only adds the rate of raw audio.
fn write_format(
    media_type: Option<&str>,
    rate: Option<u64>,
    layout: &Layout,
    stored: bool,
) -> Option<Object> {
    let media_type = media_type?;
    if !stored && rate.is_none() && !layout.is_typed("format") {
        return None;
    }
    let mut format = typed(media_type);
    format.put_some("sample_rate", rate);
    Some(format)
}

const SVG_USAGE: &[Group] = &[(
    "",
    &[
        ("input_tokens", |counts: &mut TokenCounts| &mut counts.input),
        ("output_tokens", |counts| &mut counts.output),
        ("reasoning_tokens", |counts| &mut counts.reasoning),
    ],
)];

/// Reads an image generation call whose image has arrived. `None` leaves the reader untouched.
pub(super) fn read_generated(reader: &mut Reader) -> Option<Media> {
    if !is_filled(reader.peek("result")) {
        return None;
    }
    read_image(reader, "result")
}

/// Reads an image with its bytes in the member `key`.
pub(super) fn read_image(reader: &mut Reader, key: &str) -> Option<Media> {
    let data = reader.take_spelled(key, base64)?;
    let generated = read_facts(reader);
    let media_type = image_type(generated.output_format.as_deref(), &data);
    Some(Media {
        generated: Some(generated),
        ..media(Medium::Image, Source::Inline { data }, media_type)
    })
}

/// Reads a preview from the first of `keys` that holds one.
pub(super) fn read_preview(reader: &mut Reader, keys: &[&str]) -> Option<(Source, Option<String>)> {
    let data = keys
        .iter()
        .find_map(|key| reader.take_spelled(key, base64))?;
    let format = reader.peek("output_format").and_then(Value::as_str);
    let media_type = image_type(format, &data);
    Some((Source::Inline { data }, media_type))
}

fn image_type(format: Option<&str>, data: &str) -> Option<String> {
    match format {
        Some("svg") => Some("image/svg+xml".to_owned()),
        Some(format) => Some(format!("image/{format}")),
        None => infer_mime(data, None).map(str::to_owned),
    }
}

/// The `output_format` behind a media type.
pub(super) fn image_format(media_type: &str) -> Option<&str> {
    let name = media_type.strip_prefix("image/")?;
    Some(name.strip_suffix("+xml").unwrap_or(name))
}

/// Speech before its first piece.
pub(super) fn silence() -> Media {
    let source = Source::Inline {
        data: String::new(),
    };
    Media {
        generated: Some(Generated::default()),
        ..media(Medium::Audio, source, None)
    }
}

/// Reads what a call or an event says about its image.
pub(super) fn read_facts(reader: &mut Reader) -> Generated {
    let svg_usage = reader.object("svg_usage", |usage| {
        Box::new(UsageIteration {
            name: "svg".to_owned(),
            model: usage.take("model", filled),
            counts: usage::read(SVG_USAGE, usage),
            native: None,
        })
    });
    Generated {
        revised_prompt: reader.take("revised_prompt", filled),
        size: reader.take("size", filled),
        quality: reader.take("quality", filled),
        background: reader.take("background", filled),
        output_format: reader.take("output_format", filled),
        svg_usage,
        ..Generated::default()
    }
}

/// Reads the speech that a Responses gateway puts into a message.
pub(super) fn read_speech(reader: &mut Reader) -> Option<Media> {
    let data = reader.take_spelled("data", base64)?;
    let media_type = reader.take("media_type", filled);
    Some(Media {
        generated: Some(Generated {
            transcript: reader.take("transcript", string),
            expires_at: reader.take("expires_at", signed),
            ..Generated::default()
        }),
        ..media(Medium::Audio, Source::Inline { data }, media_type)
    })
}

/// An image generation call whose image did not come.
pub(super) fn no_image() -> Object {
    let mut object = typed("image_generation_call");
    object.put("status", "failed");
    object.put("result", Value::Null);
    object
}

/// Writes an image generation call.
pub(super) fn write_generated(media: Media, layout: &Layout) -> Result<Object, Unsupported> {
    let Media {
        source,
        media_type,
        generated,
        // An output has none of these.
        medium: _,
        filename: _,
        title: _,
        context: _,
        detail: _,
        purpose: _,
        thought: _,
    } = media;
    let Source::Inline { data } = source else {
        return Err(unsupported("a generated image without its bytes"));
    };
    let mut object = typed("image_generation_call");
    object.put("result", write_base64(data, layout.spelling("result")));
    let mut generated = generated.unwrap_or_default();
    if layout.is_empty() {
        object.put("status", "completed");
        let format = media_type.as_deref().and_then(image_format);
        let format = format.map(str::to_owned);
        generated.output_format = generated.output_format.or(format);
    }
    write_facts(generated, &mut object);
    Ok(object)
}

pub(super) fn write_facts(generated: Generated, object: &mut Object) {
    let Generated {
        // The image tool of the request names the model.
        model: _,
        revised_prompt,
        size,
        quality,
        background,
        output_format,
        transcript,
        expires_at,
        svg_usage,
    } = generated;
    object.put_some("revised_prompt", revised_prompt);
    object.put_some("size", size);
    object.put_some("quality", quality);
    object.put_some("background", background);
    object.put_some("output_format", output_format);
    object.put_some("transcript", transcript);
    object.put_some("expires_at", expires_at);
    if let Some(run) = svg_usage {
        let UsageIteration {
            name: _,
            model,
            counts,
            native: _,
        } = *run;
        let mut usage = usage::write(SVG_USAGE, &counts, &Layout::default());
        usage.put_some("model", model);
        object.put("svg_usage", usage);
    }
}

pub(super) fn write_speech(media: Media, layout: &Layout) -> Result<Object, Unsupported> {
    let Media {
        source,
        media_type,
        generated,
        // An output has none of these.
        medium: _,
        filename: _,
        title: _,
        context: _,
        detail: _,
        purpose: _,
        thought: _,
    } = media;
    let Source::Inline { data } = source else {
        return Err(unsupported("speech without its bytes"));
    };
    let mut object = typed("output_audio");
    object.put("data", write_base64(data, layout.spelling("data")));
    object.put_some("media_type", media_type);
    write_facts(generated.unwrap_or_default(), &mut object);
    Ok(object)
}

/// Reads the mask of an image tool, which names its source like an image part.
pub(super) fn read_mask(value: Value) -> Result<(Box<Media>, Slot), Value> {
    let Value::Object(object) = value else {
        return Err(value);
    };
    let mut reader = Reader::new(object);
    match read_input("input_image", &mut reader) {
        Some(media) => {
            let purpose = MediaUse::EditMask;
            let slot = Slot::Object(reader.finish());
            Ok((Box::new(Media { purpose, ..media }), slot))
        }
        None => Err(reader.into_object().map_or(Value::Null, Value::Object)),
    }
}

pub(super) fn write_mask(mask: Media, native: bool) -> Result<Object, Unsupported> {
    let mut object = write_input(mask, &Layout::default(), native)?;
    object.shift_remove("type");
    if !native {
        object.shift_remove("detail");
    }
    Ok(object)
}
