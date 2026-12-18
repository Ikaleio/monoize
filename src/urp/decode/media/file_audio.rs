use super::{document_shape, media_metadata};
use crate::urp::decode::split_extra;
use crate::urp::{AudioSource, FileSource, MediaMetadata, Node, OrdinaryRole};
use serde_json::{Map, Value};
use std::collections::HashMap;

pub(super) fn has_valid_file_source(obj: &Map<String, Value>) -> bool {
    let Some(t) = obj.get("type").and_then(Value::as_str) else {
        return false;
    };
    if !matches!(t, "input_file" | "output_file" | "document" | "file") {
        return false;
    }
    if obj.get("file_id").and_then(Value::as_str).is_some()
        || obj.get("url").and_then(Value::as_str).is_some()
        || obj.get("file_url").and_then(Value::as_str).is_some()
        || obj
            .get("file_data")
            .or_else(|| obj.get("data"))
            .and_then(Value::as_str)
            .is_some()
    {
        return true;
    }
    if let Some(file) = obj.get("file").and_then(Value::as_object)
        && (file.get("file_id").and_then(Value::as_str).is_some()
            || file.get("file_data").and_then(Value::as_str).is_some())
    {
        return true;
    }
    if let Some(src) = obj.get("source").and_then(Value::as_object) {
        return match src.get("type").and_then(Value::as_str) {
            Some("file") => src.get("file_id").and_then(Value::as_str).is_some(),
            Some("url") => src.get("url").and_then(Value::as_str).is_some(),
            Some("text") => src
                .get("data")
                .or_else(|| src.get("text"))
                .and_then(Value::as_str)
                .is_some(),
            Some("content") => matches!(
                src.get("content"),
                Some(Value::String(_) | Value::Array(_) | Value::Object(_))
            ),
            Some("base64") => src.get("data").and_then(Value::as_str).is_some(),
            _ => false,
        };
    }
    false
}

fn file_base64_source(filename: Option<String>, media_type: &str, data: &str) -> FileSource {
    let (media_type, data) = crate::urp::media::parse_data_url(data)
        .filter(|(mime, _)| mime.parse::<mime::Mime>().is_ok())
        .unwrap_or((media_type, data));
    FileSource::Base64 {
        media_type: if media_type == "application/octet-stream" || media_type.is_empty() {
            crate::urp::media::infer_mime(data, filename.as_deref())
        } else {
            media_type.to_string()
        },
        data: data.to_string(),
    }
}

fn parse_nested_file_source(src: &Map<String, Value>) -> Option<FileSource> {
    match src.get("type").and_then(Value::as_str) {
        Some("file") => Some(FileSource::FileId {
            file_id: src.get("file_id")?.as_str()?.to_string(),
        }),
        Some("url") => Some(FileSource::Url {
            url: src.get("url")?.as_str()?.to_string(),
        }),
        Some("text") => Some(FileSource::Text {
            text: src
                .get("data")
                .or_else(|| src.get("text"))?
                .as_str()?
                .to_string(),
        }),
        Some("content") => Some(FileSource::Content {
            content: match src.get("content")? {
                Value::String(text) => vec![serde_json::json!({"type":"text", "text":text})],
                Value::Array(content) => content.clone(),
                Value::Object(_) => vec![src.get("content")?.clone()],
                _ => return None,
            },
        }),
        Some("base64") => Some(file_base64_source(
            src.get("filename")
                .and_then(Value::as_str)
                .map(str::to_string),
            src.get("media_type")
                .and_then(Value::as_str)
                .unwrap_or("application/octet-stream"),
            src.get("data").and_then(Value::as_str)?,
        )),
        _ => None,
    }
}

pub fn parse_file_source_from_obj(obj: &Map<String, Value>) -> Option<FileSource> {
    let t = obj.get("type")?.as_str()?;
    if !matches!(t, "input_file" | "output_file" | "document" | "file") {
        return None;
    }
    if let Some(file_id) = obj.get("file_id").and_then(Value::as_str) {
        return Some(FileSource::FileId {
            file_id: file_id.to_string(),
        });
    }
    if let Some(file) = obj.get("file").and_then(Value::as_object) {
        if let Some(file_id) = file.get("file_id").and_then(Value::as_str) {
            return Some(FileSource::FileId {
                file_id: file_id.to_string(),
            });
        }
        if let Some(data) = file.get("file_data").and_then(Value::as_str) {
            if data.split_once(':').is_some_and(|(scheme, _)| {
                scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
            }) && reqwest::Url::parse(data).is_ok()
            {
                return Some(FileSource::Url {
                    url: data.to_owned(),
                });
            }
            return Some(file_base64_source(
                file.get("filename")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                "application/octet-stream",
                data,
            ));
        }
    }
    if let Some(url) = obj.get("url").and_then(Value::as_str) {
        return Some(FileSource::Url {
            url: url.to_string(),
        });
    }
    if let Some(url) = obj.get("file_url").and_then(Value::as_str) {
        return Some(FileSource::Url {
            url: url.to_string(),
        });
    }
    if let Some(src) = obj.get("source").and_then(Value::as_object) {
        return parse_nested_file_source(src);
    }
    let data = obj
        .get("file_data")
        .or_else(|| obj.get("data"))
        .and_then(Value::as_str)?;
    Some(file_base64_source(
        obj.get("filename")
            .and_then(Value::as_str)
            .map(str::to_string),
        obj.get("media_type")
            .and_then(Value::as_str)
            .unwrap_or("application/octet-stream"),
        data,
    ))
}

pub fn parse_file_node_from_obj(obj: &Map<String, Value>, role: OrdinaryRole) -> Option<Node> {
    let source = parse_file_source_from_obj(obj)?;
    let mut extra_body = split_extra(
        obj,
        &[
            "type",
            "url",
            "file_url",
            "source",
            "file_data",
            "data",
            "filename",
            "media_type",
            "file_id",
            "file",
            "detail",
            "title",
            "context",
            "citations",
        ],
    );
    let mut metadata = media_metadata(obj, matches!(source, FileSource::FileId { .. }), true);
    metadata.resource = metadata
        .resource
        .or_else(|| crate::urp::media::document_resource(&source));
    document_shape(obj, &mut extra_body);
    Some(Node::File {
        metadata,
        id: None,
        role,
        source,
        extra_body,
    })
}

fn audio_format_mime(format: &str) -> Option<&'static str> {
    Some(match format {
        "wav" => "audio/wav",
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "opus" => "audio/opus",
        "aac" => "audio/aac",
        "ogg" => "audio/ogg",
        "m4a" => "audio/mp4",
        "webm" => "audio/webm",
        "pcm16" => "audio/pcm",
        _ => return None,
    })
}

fn parse_audio_source(
    body: &Map<String, Value>,
    source_body: &Map<String, Value>,
    source_kind: Option<&str>,
    media_type: Option<&str>,
) -> Option<AudioSource> {
    let url = source_body
        .get("url")
        .or_else(|| body.get("audio_url").filter(|url| url.is_string()))
        .or_else(|| body.get("audio_url").and_then(|url| url.get("url")))
        .and_then(Value::as_str);
    if let Some(url) = url {
        if source_kind == Some("base64") {
            return None;
        }
        return Some(match crate::urp::media::parse_data_url(url) {
            Some((mime, data)) => AudioSource::Base64 {
                media_type: mime.into(),
                data: data.into(),
            },
            None => AudioSource::Url { url: url.into() },
        });
    }
    if source_kind == Some("url") {
        return None;
    }
    let data = source_body
        .get("data")
        .or_else(|| body.get("audio_base64"))?
        .as_str()?;
    let (mime, data) = crate::urp::media::parse_data_url(data)
        .map(|(mime, data)| (mime.to_owned(), data))
        .unwrap_or_else(|| {
            (
                media_type
                    .map(str::to_owned)
                    .unwrap_or_else(|| crate::urp::media::infer_mime(data, None)),
                data,
            )
        });
    Some(AudioSource::Base64 {
        media_type: mime,
        data: data.into(),
    })
}

fn apply_responses_audio_format(
    obj: &Map<String, Value>,
    source: &mut AudioSource,
    extra_body: &mut HashMap<String, Value>,
) -> Option<()> {
    if obj.get("type")?.as_str() != Some("input_audio") || !obj.contains_key("audio_url") {
        return Some(());
    }
    if obj.contains_key("file_id") {
        return None;
    }
    let Some(format) = obj.get("format") else {
        return Some(());
    };
    let format = format.as_object()?;
    let AudioSource::Base64 { media_type, .. } = source else {
        return None;
    };
    let encoding = format.get("type")?.as_str()?;
    if !encoding.eq_ignore_ascii_case(media_type) {
        return None;
    }
    if encoding == "audio/pcm" {
        let rate = format.get("sample_rate")?.as_u64()?;
        if !(8_000..=48_000).contains(&rate) {
            return None;
        }
        *media_type = format!("audio/pcm;rate={rate}");
    } else if format.contains_key("sample_rate") {
        return None;
    }
    extra_body.insert(
        crate::urp::RESPONSES_AUDIO_FORMAT_SHAPE_KEY.into(),
        Value::Object(
            split_extra(format, &["type", "sample_rate"])
                .into_iter()
                .collect(),
        ),
    );
    Some(())
}

pub fn parse_audio_node_from_obj(obj: &Map<String, Value>, role: OrdinaryRole) -> Option<Node> {
    if !matches!(
        obj.get("type").and_then(Value::as_str),
        Some("input_audio" | "audio" | "output_audio")
    ) {
        return None;
    }
    let body = obj
        .get("input_audio")
        .or_else(|| obj.get("audio"))
        .and_then(Value::as_object)
        .unwrap_or(obj);
    let native_source = body.get("source").and_then(Value::as_object);
    if native_source.is_some_and(|source| {
        !matches!(
            source.get("type").and_then(Value::as_str),
            Some("base64" | "url")
        )
    }) {
        return None;
    }
    let source_body = native_source.unwrap_or(body);
    let source_kind = native_source
        .and_then(|source| source.get("type"))
        .and_then(Value::as_str);
    let media_type = source_body
        .get("media_type")
        .or_else(|| body.get("media_type"))
        .or_else(|| body.get("audio_url").and_then(|url| url.get("media_type")))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| {
            body.get("format")
                .and_then(Value::as_str)
                .and_then(audio_format_mime)
                .map(str::to_owned)
        });
    let mut source = parse_audio_source(body, source_body, source_kind, media_type.as_deref())?;
    let resource = match &source {
        AudioSource::Url { url } => crate::urp::media::resource_for_url(url),
        _ => None,
    };
    let mut extra_body = split_extra(
        obj,
        &[
            "type",
            "input_audio",
            "audio",
            "source",
            "audio_url",
            "url",
            "data",
            "audio_base64",
            "media_type",
            "format",
            "id",
            "transcript",
            "expires_at",
        ],
    );
    apply_responses_audio_format(obj, &mut source, &mut extra_body)?;
    Some(Node::Audio {
        metadata: MediaMetadata {
            media_type: matches!(source, AudioSource::Url { .. })
                .then_some(media_type)
                .flatten(),
            resource,
            reference_id: body.get("id").and_then(Value::as_str).map(str::to_owned),
            transcript: body
                .get("transcript")
                .and_then(Value::as_str)
                .map(str::to_owned),
            expires_at: body.get("expires_at").and_then(Value::as_i64),
            ..Default::default()
        },
        id: None,
        role,
        source,
        extra_body,
    })
}
