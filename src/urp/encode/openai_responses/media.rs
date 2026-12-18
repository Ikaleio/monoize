//! Responses input media parts and media carrier validation.

use crate::urp::encode::{data_url_from_base64, merge_extra, take_or_clone};
use crate::urp::{
    AudioSource, FileSource, ImageSource, MediaMetadata, Node, OrdinaryRole, ProviderProtocol,
    RESPONSES_AUDIO_FORMAT_SHAPE_KEY, RESPONSES_CONTENT_PART_SHAPE_KEY, ToolResultContent,
};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

fn build_input_image(
    field_key: &'static str,
    field_value: String,
    detail: Option<&str>,
    extra_body: &HashMap<String, Value>,
) -> Value {
    let mut obj = Map::new();
    merge_extra(&mut obj, extra_body);
    for key in [
        "type",
        "source",
        "image_url",
        "url",
        "file_id",
        "detail",
        "filename",
        "media_type",
    ] {
        obj.remove(key);
    }
    obj.insert("type".into(), json!("input_image"));
    obj.insert(field_key.into(), Value::String(field_value));
    if field_key == "file_id"
        && extra_body.get(RESPONSES_CONTENT_PART_SHAPE_KEY) == Some(&Value::Null)
    {
        obj.insert("image_url".into(), Value::Null);
    }
    if let Some(detail) = detail {
        obj.insert("detail".into(), json!(detail));
    }
    Value::Object(obj)
}

pub(crate) fn encode_input_image(
    source: &ImageSource,
    metadata: &MediaMetadata,
    extra_body: &HashMap<String, Value>,
) -> Option<Value> {
    let (key, value, detail) = match source {
        ImageSource::Url { url, detail } => ("image_url", url.clone(), detail.as_deref()),
        ImageSource::Base64 { media_type, data } => (
            "image_url",
            format!("data:{media_type};base64,{data}"),
            metadata.detail.as_deref(),
        ),
        ImageSource::FileId { file_id, detail }
            if crate::urp::media::resource_matches(metadata, ProviderProtocol::Responses) =>
        {
            ("file_id", file_id.clone(), detail.as_deref())
        }
        ImageSource::FileId { .. } => return None,
    };
    Some(build_input_image(key, value, detail, extra_body))
}

pub(super) fn encode_input_image_in_place(
    source: &mut ImageSource,
    metadata: &MediaMetadata,
    extra_body: &HashMap<String, Value>,
    consume: bool,
) -> Option<Value> {
    let (key, value, detail) = match source {
        ImageSource::Url { url, detail } => {
            ("image_url", take_or_clone(url, consume), detail.as_deref())
        }
        ImageSource::Base64 { media_type, data } => (
            "image_url",
            data_url_from_base64(media_type, data, consume),
            metadata.detail.as_deref(),
        ),
        ImageSource::FileId { file_id, detail }
            if crate::urp::media::resource_matches(metadata, ProviderProtocol::Responses) =>
        {
            (
                "file_id",
                take_or_clone(file_id, consume),
                detail.as_deref(),
            )
        }
        ImageSource::FileId { .. } => return None,
    };
    Some(build_input_image(key, value, detail, extra_body))
}

fn build_input_file(
    field_key: &'static str,
    field_value: String,
    metadata: &MediaMetadata,
    extra_body: &HashMap<String, Value>,
) -> Value {
    let mut obj = Map::new();
    merge_extra(&mut obj, extra_body);
    for key in [
        "type",
        "source",
        "file_url",
        "url",
        "file_id",
        "file_data",
        "filename",
        "detail",
        "media_type",
    ] {
        obj.remove(key);
    }
    obj.insert("type".into(), json!("input_file"));
    obj.insert(field_key.into(), Value::String(field_value));
    if let Some(filename) = &metadata.filename {
        obj.insert("filename".into(), json!(filename));
    }
    if let Some(detail) = &metadata.detail {
        obj.insert("detail".into(), json!(detail));
    }
    Value::Object(obj)
}

pub(crate) fn encode_input_file(
    source: &FileSource,
    metadata: &MediaMetadata,
    extra_body: &HashMap<String, Value>,
) -> Option<Value> {
    if is_audio_file(extra_body) {
        return match source {
            FileSource::FileId { file_id }
                if crate::urp::media::resource_matches(metadata, ProviderProtocol::Responses) =>
            {
                let format = metadata
                    .media_type
                    .as_deref()
                    .and_then(crate::urp::media::responses_audio_format);
                Some(build_input_audio(
                    "file_id",
                    file_id.clone(),
                    format,
                    extra_body,
                ))
            }
            FileSource::Base64 { media_type, data } => {
                let format = crate::urp::media::responses_audio_format(media_type)?;
                Some(build_input_audio(
                    "audio_url",
                    format!("data:{};base64,{data}", format.0),
                    Some(format),
                    extra_body,
                ))
            }
            _ => None,
        };
    }
    let (key, value) = match source {
        FileSource::Url { url } => ("file_url", url.clone()),
        FileSource::FileId { file_id }
            if crate::urp::media::resource_matches(metadata, ProviderProtocol::Responses) =>
        {
            ("file_id", file_id.clone())
        }
        FileSource::Base64 { media_type, data } => {
            ("file_data", format!("data:{media_type};base64,{data}"))
        }
        FileSource::FileId { .. } | FileSource::Text { .. } | FileSource::Content { .. } => {
            return None;
        }
    };
    Some(build_input_file(key, value, metadata, extra_body))
}

pub(super) fn encode_input_file_in_place(
    source: &mut FileSource,
    metadata: &MediaMetadata,
    extra_body: &HashMap<String, Value>,
    consume: bool,
) -> Option<Value> {
    if is_audio_file(extra_body) {
        return encode_input_file(source, metadata, extra_body);
    }
    let (key, value) = match source {
        FileSource::Url { url } => ("file_url", take_or_clone(url, consume)),
        FileSource::FileId { file_id }
            if crate::urp::media::resource_matches(metadata, ProviderProtocol::Responses) =>
        {
            ("file_id", take_or_clone(file_id, consume))
        }
        FileSource::Base64 { media_type, data } => {
            ("file_data", data_url_from_base64(media_type, data, consume))
        }
        FileSource::FileId { .. } | FileSource::Text { .. } | FileSource::Content { .. } => {
            return None;
        }
    };
    Some(build_input_file(key, value, metadata, extra_body))
}

pub(super) fn encode_input_audio(
    source: &mut AudioSource,
    extra_body: &HashMap<String, Value>,
    consume: bool,
) -> Option<Value> {
    let AudioSource::Base64 { media_type, data } = source else {
        return None;
    };
    let format = crate::urp::media::responses_audio_format(media_type)?;
    Some(build_input_audio(
        "audio_url",
        data_url_from_base64(format.0, data, consume),
        Some(format),
        extra_body,
    ))
}

fn is_audio_file(extra_body: &HashMap<String, Value>) -> bool {
    extra_body
        .get(RESPONSES_CONTENT_PART_SHAPE_KEY)
        .and_then(Value::as_str)
        == Some("input_audio")
}

fn build_input_audio(
    field: &'static str,
    source: String,
    format: Option<(&str, Option<u32>)>,
    extra_body: &HashMap<String, Value>,
) -> Value {
    let mut part = Map::new();
    merge_extra(&mut part, extra_body);
    for key in [
        "source",
        "file_id",
        "audio_url",
        "url",
        "data",
        "audio",
        "audio_base64",
        "input_audio",
        "format",
        "media_type",
    ] {
        part.remove(key);
    }
    part.insert("type".into(), json!("input_audio"));
    part.insert(field.into(), Value::String(source));
    let shape = extra_body
        .get(RESPONSES_AUDIO_FORMAT_SHAPE_KEY)
        .and_then(Value::as_object);
    if let Some((mime, rate)) = format
        && (rate.is_some() || shape.is_some() || field == "file_id")
    {
        let mut format = shape.cloned().unwrap_or_default();
        format.insert("type".into(), json!(mime));
        if let Some(rate) = rate {
            format.insert("sample_rate".into(), json!(rate));
        }
        part.insert("format".into(), Value::Object(format));
    }
    Value::Object(part)
}

pub(super) fn reject_opaque_audio(nodes: &[Node]) -> Result<(), String> {
    fn audio_kind(kind: &str) -> bool {
        matches!(kind, "audio" | "input_audio" | "output_audio")
    }
    for node in nodes {
        let unsupported = match node {
            Node::ProviderItem { item_type, .. } => audio_kind(item_type),
            Node::File {
                role,
                source,
                extra_body,
                ..
            } if is_audio_file(extra_body) => {
                *role != OrdinaryRole::User || !matches!(source, FileSource::FileId { .. })
            }
            Node::ToolResult { content, .. } => content.iter().any(|part| match part {
                ToolResultContent::ProviderItem { item_type, .. } => audio_kind(item_type),
                ToolResultContent::File {
                    source, extra_body, ..
                } if is_audio_file(extra_body) => !matches!(
                    source,
                    FileSource::Base64 { .. } | FileSource::FileId { .. }
                ),
                _ => false,
            }),
            _ => false,
        };
        if unsupported {
            return Err(
                "Responses input audio requires inline bytes or a file ID in a user message or tool result."
                    .into(),
            );
        }
    }
    Ok(())
}
