use super::{media_metadata, take_data_url_in_place};
use crate::urp::decode::split_extra;
use crate::urp::{ImageSource, Node, OrdinaryRole};
use serde_json::{Map, Value};

const IMAGE_KNOWN_FIELDS: &[&str] = &[
    "type",
    "image_url",
    "detail",
    "url",
    "image_base64",
    "media_type",
    "source",
    "file_id",
];

fn image_source_from_url_str(url: &str, detail: Option<String>) -> ImageSource {
    if let Some((mime, data)) = crate::urp::media::parse_data_url(url) {
        return ImageSource::Base64 {
            media_type: mime.into(),
            data: data.into(),
        };
    }
    ImageSource::Url {
        url: url.to_string(),
        detail,
    }
}

fn image_source_from_owned_url(url: String, detail: Option<String>) -> ImageSource {
    match take_data_url_in_place(url) {
        Ok((media_type, data)) => ImageSource::Base64 { media_type, data },
        Err(url) => ImageSource::Url { url, detail },
    }
}

fn parse_nested_image_source(
    obj: &Map<String, Value>,
    src: &Map<String, Value>,
) -> Option<ImageSource> {
    let detail = || {
        obj.get("detail")
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    match src.get("type").and_then(Value::as_str) {
        Some("file") => Some(ImageSource::FileId {
            file_id: src.get("file_id")?.as_str()?.to_string(),
            detail: detail(),
        }),
        Some("url") => Some(image_source_from_url_str(
            src.get("url")?.as_str()?,
            detail(),
        )),
        Some("base64") => {
            let data = src.get("data").and_then(Value::as_str)?;
            let media_type = src
                .get("media_type")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| crate::urp::media::infer_mime(data, None));
            Some(ImageSource::Base64 {
                media_type,
                data: data.to_string(),
            })
        }
        _ => None,
    }
}

pub fn parse_image_source_from_obj(obj: &Map<String, Value>) -> Option<ImageSource> {
    let t = obj.get("type")?.as_str()?;
    if !matches!(t, "image_url" | "input_image" | "output_image" | "image") {
        return None;
    }
    let detail = || {
        obj.get("detail")
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    if let Some(file_id) = obj.get("file_id").and_then(Value::as_str) {
        return Some(ImageSource::FileId {
            file_id: file_id.to_string(),
            detail: detail(),
        });
    }
    if let Some(url) = obj.get("image_url").and_then(Value::as_str) {
        return Some(image_source_from_url_str(url, detail()));
    }
    if let Some(url_obj) = obj.get("image_url").and_then(Value::as_object) {
        let url = url_obj.get("url")?.as_str()?;
        let nested_detail = url_obj
            .get("detail")
            .and_then(Value::as_str)
            .map(str::to_string);
        return Some(image_source_from_url_str(url, nested_detail));
    }
    if let Some(url) = obj.get("url").and_then(Value::as_str) {
        return Some(image_source_from_url_str(url, detail()));
    }
    if let Some(data) = obj.get("image_base64").and_then(Value::as_str) {
        return Some(ImageSource::Base64 {
            media_type: obj
                .get("media_type")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| crate::urp::media::infer_mime(data, None)),
            data: data.to_string(),
        });
    }
    let src = obj.get("source").and_then(Value::as_object)?;
    parse_nested_image_source(obj, src)
}

fn take_string_member(obj: &mut Map<String, Value>, key: &str) -> Option<String> {
    match obj.get_mut(key)? {
        Value::String(s) => Some(std::mem::take(s)),
        _ => None,
    }
}

fn parse_nested_image_source_mut(obj: &mut Map<String, Value>) -> Option<ImageSource> {
    let src_kind = obj
        .get("source")
        .and_then(Value::as_object)
        .and_then(|s| s.get("type"))
        .and_then(Value::as_str)?;
    match src_kind {
        "file" => {
            obj.get("source")?.as_object()?.get("file_id")?.as_str()?;
            let detail = take_string_member(obj, "detail");
            let src = obj.get_mut("source")?.as_object_mut()?;
            let file_id = take_string_member(src, "file_id")?;
            Some(ImageSource::FileId { file_id, detail })
        }
        "url" => {
            obj.get("source")?.as_object()?.get("url")?.as_str()?;
            let detail = take_string_member(obj, "detail");
            let src = obj.get_mut("source")?.as_object_mut()?;
            let url = take_string_member(src, "url")?;
            Some(image_source_from_owned_url(url, detail))
        }
        "base64" => {
            obj.get("source")?.as_object()?.get("data")?.as_str()?;
            let src = obj.get_mut("source")?.as_object_mut()?;
            let data = take_string_member(src, "data")?;
            let media_type = take_string_member(src, "media_type")
                .unwrap_or_else(|| crate::urp::media::infer_mime(&data, None));
            Some(ImageSource::Base64 { media_type, data })
        }
        _ => None,
    }
}

fn parse_image_source_from_obj_mut(obj: &mut Map<String, Value>) -> Option<ImageSource> {
    let t = obj.get("type")?.as_str()?;
    if !matches!(t, "image_url" | "input_image" | "output_image" | "image") {
        return None;
    }
    if obj.get("file_id").and_then(Value::as_str).is_some() {
        let file_id = take_string_member(obj, "file_id")?;
        let detail = take_string_member(obj, "detail");
        return Some(ImageSource::FileId { file_id, detail });
    }
    if obj.get("image_url").and_then(Value::as_str).is_some() {
        let url = take_string_member(obj, "image_url")?;
        let detail = take_string_member(obj, "detail");
        return Some(image_source_from_owned_url(url, detail));
    }
    if obj
        .get("image_url")
        .and_then(Value::as_object)
        .and_then(|u| u.get("url"))
        .and_then(Value::as_str)
        .is_some()
    {
        let url_obj = obj.get_mut("image_url")?.as_object_mut()?;
        let url = take_string_member(url_obj, "url")?;
        let detail = take_string_member(url_obj, "detail");
        return Some(image_source_from_owned_url(url, detail));
    }
    if obj.get("url").and_then(Value::as_str).is_some() {
        let url = take_string_member(obj, "url")?;
        let detail = take_string_member(obj, "detail");
        return Some(image_source_from_owned_url(url, detail));
    }
    if obj.get("image_base64").and_then(Value::as_str).is_some() {
        let data = take_string_member(obj, "image_base64")?;
        let media_type = take_string_member(obj, "media_type")
            .unwrap_or_else(|| crate::urp::media::infer_mime(&data, None));
        return Some(ImageSource::Base64 { media_type, data });
    }
    parse_nested_image_source_mut(obj)
}

pub(super) fn has_valid_image_source(obj: &Map<String, Value>) -> bool {
    let Some(t) = obj.get("type").and_then(Value::as_str) else {
        return false;
    };
    if !matches!(t, "image_url" | "input_image" | "output_image" | "image") {
        return false;
    }
    if obj.get("file_id").and_then(Value::as_str).is_some()
        || obj.get("image_url").and_then(Value::as_str).is_some()
        || obj
            .get("image_url")
            .and_then(Value::as_object)
            .and_then(|u| u.get("url"))
            .and_then(Value::as_str)
            .is_some()
        || obj.get("url").and_then(Value::as_str).is_some()
        || obj.get("image_base64").and_then(Value::as_str).is_some()
    {
        return true;
    }
    if let Some(src) = obj.get("source").and_then(Value::as_object) {
        return match src.get("type").and_then(Value::as_str) {
            Some("file") => src.get("file_id").and_then(Value::as_str).is_some(),
            Some("url") => src.get("url").and_then(Value::as_str).is_some(),
            Some("base64") => src.get("data").and_then(Value::as_str).is_some(),
            _ => false,
        };
    }
    false
}

pub fn parse_image_node_from_obj(obj: &Map<String, Value>, role: OrdinaryRole) -> Option<Node> {
    let source = parse_image_source_from_obj(obj)?;
    let extra_body = split_extra(obj, IMAGE_KNOWN_FIELDS);
    let metadata = media_metadata(obj, matches!(source, ImageSource::FileId { .. }), false);
    Some(Node::Image {
        metadata,
        id: None,
        role,
        source,
        extra_body,
    })
}

pub(crate) fn parse_image_node_from_obj_mut(
    obj: &mut Map<String, Value>,
    role: OrdinaryRole,
) -> Option<Node> {
    if !has_valid_image_source(obj) {
        return None;
    }
    let is_file_id = obj.get("file_id").and_then(Value::as_str).is_some()
        || (obj.get("image_url").is_none()
            && obj.get("url").is_none()
            && obj.get("image_base64").is_none()
            && obj
                .get("source")
                .and_then(Value::as_object)
                .and_then(|s| s.get("type"))
                .and_then(Value::as_str)
                == Some("file"));
    // Compute metadata BEFORE moving `url`/`data` out of `obj` so `data:` detection
    // and resource provenance observe the intact fields.
    let metadata = media_metadata(obj, is_file_id, false);
    let source = parse_image_source_from_obj_mut(obj)?;
    let extra_body = split_extra(obj, IMAGE_KNOWN_FIELDS);
    Some(Node::Image {
        metadata,
        id: None,
        role,
        source,
        extra_body,
    })
}
