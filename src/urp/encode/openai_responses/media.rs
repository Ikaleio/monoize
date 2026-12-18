//! Responses input media parts and media carrier validation.

use crate::urp::encode::{data_url_from_base64, merge_extra, take_or_clone};
use crate::urp::{
    AudioSource, FileSource, ImageSource, MediaMetadata, Node, ProviderProtocol,
    RESPONSES_AUDIO_FORMAT_SHAPE_KEY, ToolResultContent,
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
    let (mime, rate) = crate::urp::media::responses_audio_format(media_type)?;
    let mut part = Map::new();
    merge_extra(&mut part, extra_body);
    for key in [
        "source",
        "file_id",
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
    part.insert(
        "audio_url".into(),
        Value::String(data_url_from_base64(mime, data, consume)),
    );
    let shape = extra_body
        .get(RESPONSES_AUDIO_FORMAT_SHAPE_KEY)
        .and_then(Value::as_object);
    if rate.is_some() || shape.is_some() {
        let mut format = shape.cloned().unwrap_or_default();
        format.insert("type".into(), json!(mime));
        if let Some(rate) = rate {
            format.insert("sample_rate".into(), json!(rate));
        }
        part.insert("format".into(), Value::Object(format));
    }
    Some(Value::Object(part))
}

pub(super) fn reject_opaque_audio(nodes: &[Node]) -> Result<(), String> {
    fn audio_kind(kind: &str) -> bool {
        matches!(kind, "audio" | "input_audio" | "output_audio")
    }
    for node in nodes {
        let unsupported = match node {
            Node::ProviderItem { item_type, .. } => audio_kind(item_type),
            Node::ToolResult { content, .. } => content.iter().any(|part| {
                matches!(part, ToolResultContent::ProviderItem { item_type, .. } if audio_kind(item_type))
            }),
            _ => false,
        };
        if unsupported {
            return Err("Responses audio must use a typed audio node".into());
        }
    }
    Ok(())
}
