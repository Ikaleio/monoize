mod file_audio;
mod image;

pub use file_audio::{
    parse_audio_node_from_obj, parse_file_node_from_obj, parse_file_source_from_obj,
};
pub(crate) use image::parse_image_node_from_obj_mut;
pub use image::{parse_image_node_from_obj, parse_image_source_from_obj};

use crate::urp::{
    DOCUMENT_CONTENT_STRING_EXTRA_KEY, MediaMetadata, MediaResource, Node, OrdinaryRole,
    ProviderProtocol,
};
use file_audio::has_valid_file_source;
use image::has_valid_image_source;
use serde_json::{Map, Value};
use std::collections::HashMap;

pub(crate) fn take_data_url_in_place(mut url: String) -> Result<(String, String), String> {
    let Some(comma_pos) = url.find(',') else {
        return Err(url);
    };
    let header = &url[..comma_pos];
    let Some(mime) = header
        .strip_prefix("data:")
        .and_then(|h| h.strip_suffix(";base64"))
    else {
        return Err(url);
    };
    if mime.is_empty() {
        return Err(url);
    }
    let media_type = mime.to_owned();
    url.drain(..=comma_pos);
    Ok((media_type, url))
}

/// Parses one image, file, or audio content block into a node of `role`. Returns `Ok(None)` for
/// any other block type and `Err` for a media block type whose payload is malformed.
pub fn parse_compatible_media_node(
    obj: &Map<String, Value>,
    role: OrdinaryRole,
) -> Result<Option<Node>, String> {
    let kind = obj.get("type").and_then(Value::as_str).unwrap_or("");
    let node = match kind {
        "image" | "image_url" | "input_image" | "output_image" => {
            parse_image_node_from_obj(obj, role)
        }
        "file" | "document" | "input_file" | "output_file" => parse_file_node_from_obj(obj, role),
        "audio" | "input_audio" | "output_audio" => parse_audio_node_from_obj(obj, role),
        _ => return Ok(None),
    };
    node.map(Some)
        .ok_or_else(|| format!("Malformed {kind} content block."))
}

/// Owned-mutation variant of [`parse_compatible_media_node`] that moves image
/// URLs and base64 payloads out of `obj` without cloning.
pub(crate) fn parse_compatible_media_node_mut(
    obj: &mut Map<String, Value>,
    role: OrdinaryRole,
) -> Result<Option<Node>, String> {
    let kind = obj.get("type").and_then(Value::as_str).unwrap_or("");
    match kind {
        "image" | "image_url" | "input_image" | "output_image" => {
            let kind_owned = kind.to_owned();
            parse_image_node_from_obj_mut(obj, role)
                .map(Some)
                .ok_or_else(|| format!("Malformed {kind_owned} content block."))
        }
        "file" | "document" | "input_file" | "output_file" => {
            let kind_owned = kind.to_owned();
            parse_file_node_from_obj(obj, role)
                .map(Some)
                .ok_or_else(|| format!("Malformed {kind_owned} content block."))
        }
        "audio" | "input_audio" | "output_audio" => {
            let kind_owned = kind.to_owned();
            parse_audio_node_from_obj(obj, role)
                .map(Some)
                .ok_or_else(|| format!("Malformed {kind_owned} content block."))
        }
        _ => Ok(None),
    }
}

/// Validates that `obj` is not a malformed media content block without cloning
/// any image or file payloads.
pub(crate) fn validate_compatible_media_node(obj: &Map<String, Value>) -> Result<(), String> {
    let kind = obj.get("type").and_then(Value::as_str).unwrap_or("");
    let valid = match kind {
        "image" | "image_url" | "input_image" | "output_image" => has_valid_image_source(obj),
        "file" | "document" | "input_file" | "output_file" => has_valid_file_source(obj),
        "audio" | "input_audio" | "output_audio" => {
            parse_audio_node_from_obj(obj, OrdinaryRole::User).is_some()
        }
        _ => return Ok(()),
    };
    if valid {
        Ok(())
    } else {
        Err(format!("Malformed {kind} content block."))
    }
}

pub(super) fn media_metadata(
    obj: &Map<String, Value>,
    file_id: bool,
    document: bool,
) -> MediaMetadata {
    let source = obj.get("source").and_then(Value::as_object);
    let file = obj.get("file").and_then(Value::as_object);
    let url = obj
        .get("file_url")
        .or_else(|| obj.get("url"))
        .or_else(|| obj.get("image_url").filter(|v| v.is_string()))
        .or_else(|| obj.get("image_url").and_then(|v| v.get("url")))
        .or_else(|| source.and_then(|src| src.get("url")))
        .and_then(Value::as_str);
    let resource = if file_id {
        Some(MediaResource {
            protocol: if source
                .and_then(|src| src.get("type"))
                .and_then(Value::as_str)
                == Some("file")
            {
                ProviderProtocol::Messages
            } else {
                ProviderProtocol::Responses
            },
            provider_id: None,
            channel_id: None,
            credential_scope: None,
        })
    } else {
        url.and_then(crate::urp::media::resource_for_url)
    };
    let image_url = obj.get("image_url");
    let inline_image = url.is_some_and(|url| url.starts_with("data:"))
        || obj.contains_key("image_base64")
        || source
            .and_then(|src| src.get("type"))
            .and_then(Value::as_str)
            == Some("base64");
    MediaMetadata {
        resource,
        filename: obj
            .get("filename")
            .or_else(|| file.and_then(|f| f.get("filename")))
            .or_else(|| source.and_then(|s| s.get("filename")))
            .and_then(Value::as_str)
            .map(str::to_owned),
        detail: (document || inline_image)
            .then(|| {
                obj.get("detail")
                    .or_else(|| image_url.and_then(|v| v.get("detail")))
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .flatten(),
        document_title: document
            .then(|| obj.get("title").and_then(Value::as_str).map(str::to_owned))
            .flatten(),
        document_context: document
            .then(|| {
                obj.get("context")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .flatten(),
        document_citations: document.then(|| obj.get("citations").cloned()).flatten(),
        media_type: url.filter(|url| !url.starts_with("data:")).and_then(|_| {
            obj.get("media_type")
                .or_else(|| source.and_then(|src| src.get("media_type")))
                .or_else(|| image_url.and_then(|image| image.get("media_type")))
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or_else(|| {
                    (document && obj.get("type").and_then(Value::as_str) == Some("document"))
                        .then(|| "application/pdf".into())
                })
        }),
        ..Default::default()
    }
}

pub(super) fn document_shape(obj: &Map<String, Value>, extra: &mut HashMap<String, Value>) {
    if obj
        .get("source")
        .and_then(|v| v.get("content"))
        .is_some_and(Value::is_string)
    {
        extra.insert(DOCUMENT_CONTENT_STRING_EXTRA_KEY.into(), Value::Bool(true));
    }
}
