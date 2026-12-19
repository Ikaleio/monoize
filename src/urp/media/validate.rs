use super::prepare::prepare_tool_result_content;
use super::{
    MediaError, decode_text, infer_mime, is_audio_mime, is_text_mime, mime_essence, parse_data_url,
    protocol_matches, resource_for_url, resource_matches, validate_base64,
};
use crate::urp::{
    FileSource, ImageSource, MediaMetadata, MediaResource, Node, OrdinaryRole, ProviderProtocol,
    ToolResultContent, decode, is_internal_key,
};
use serde_json::{Value, json};

pub(super) fn check_resource(
    metadata: &MediaMetadata,
    target: ProviderProtocol,
) -> Result<(), String> {
    if let Some(resource) = &metadata.resource
        && !protocol_matches(resource.protocol, target)
    {
        return Err("The file reference belongs to another provider protocol. Supply file bytes or a public URL.".into());
    }
    Ok(())
}

pub(super) fn check_url(
    url: &str,
    metadata: &MediaMetadata,
    target: ProviderProtocol,
) -> Result<(), MediaError> {
    check_resource(metadata, target)?;
    if let Some(resource) = resource_for_url(url) {
        if metadata.resource.is_none() {
            return Err("Private media URL has no source provenance.".into());
        }
        if !protocol_matches(resource.protocol, target) {
            return Err("The private file URI cannot be sent to this provider. Supply file bytes or a public URL.".into());
        }
    }
    let parsed = reqwest::Url::parse(url).map_err(|_| "Media URL is invalid.".to_string())?;
    if parsed.scheme() == "data" {
        return Err("Media data URLs must be supplied as inline bytes.".into());
    }
    if !matches!(parsed.scheme(), "http" | "https")
        && !(parsed.scheme() == "gs" && target == ProviderProtocol::Gemini)
    {
        return Err(MediaError::capability(
            "The target does not support this media URL scheme.",
        ));
    }
    Ok(())
}

fn fast_image_mime_essence(media_type: &str) -> Option<&'static str> {
    match media_type {
        "image/png" => Some("image/png"),
        "image/jpeg" => Some("image/jpeg"),
        "image/gif" => Some("image/gif"),
        "image/webp" => Some("image/webp"),
        "image/jpg" => Some("image/jpg"),
        "image/heic" => Some("image/heic"),
        "image/heif" => Some("image/heif"),
        "image/avif" => Some("image/avif"),
        "image/jxl" => Some("image/jxl"),
        "image/svg+xml" => Some("image/svg+xml"),
        _ => None,
    }
}

fn validate_image_base64(
    media_type: &mut String,
    data: &str,
    metadata: &MediaMetadata,
    target: ProviderProtocol,
) -> Result<(), MediaError> {
    validate_base64(data)?;
    let parsed_mime;
    let (mime, already_canonical) = match fast_image_mime_essence(media_type.as_str()) {
        Some(canonical) => (canonical, true),
        None => {
            parsed_mime = media_type
                .parse::<mime::Mime>()
                .map_err(|_| "Image MIME type is invalid.".to_string())?;
            (parsed_mime.essence_str(), false)
        }
    };
    if matches!(mime, "application/octet-stream" | "image/unknown") {
        return Err(format!(
            "The target does not support image MIME type {mime}. Convert the image bytes first."
        )
        .into());
    }
    let accepted = match target {
        ProviderProtocol::Messages
        | ProviderProtocol::ChatCompletion
        | ProviderProtocol::Responses => matches!(
            mime,
            "image/png" | "image/jpeg" | "image/gif" | "image/webp"
        ),
        ProviderProtocol::Gemini => {
            metadata.generated_image && mime == "image/svg+xml"
                || matches!(
                    mime,
                    "image/png"
                        | "image/jpeg"
                        | "image/jpg"
                        | "image/webp"
                        | "image/heic"
                        | "image/heif"
                        | "image/gif"
                        | "image/avif"
                )
        }
        _ => true,
    };
    if !accepted {
        return Err(MediaError::TargetCapability(format!(
            "The target does not support image MIME type {mime}. Convert the image bytes first."
        )));
    }
    if !already_canonical {
        *media_type = mime.to_owned();
    }
    Ok(())
}

fn validate_image_url(
    url: &str,
    metadata: &mut MediaMetadata,
    target: ProviderProtocol,
    nested: bool,
) -> Result<(), MediaError> {
    check_url(url, metadata, target)?;
    if let Some(media_type) = &mut metadata.media_type {
        let parsed_mime = media_type
            .parse::<mime::Mime>()
            .map_err(|_| "Image MIME type is invalid.".to_string())?;
        let mime = parsed_mime.essence_str();
        if matches!(
            target,
            ProviderProtocol::Messages
                | ProviderProtocol::ChatCompletion
                | ProviderProtocol::Responses
        ) && !matches!(
            mime,
            "image/png" | "image/jpeg" | "image/gif" | "image/webp"
        ) {
            return Err(MediaError::TargetCapability(format!(
                "The target does not support image MIME type {mime}."
            )));
        }
        *media_type = mime.to_owned();
    }
    if nested && target == ProviderProtocol::Gemini && !resource_matches(metadata, target) {
        return Err(MediaError::capability(
            "Gemini function-result images require inline Base64 data or a Gemini file reference.",
        ));
    }
    Ok(())
}

pub(super) fn image(
    source: &mut ImageSource,
    metadata: &mut MediaMetadata,
    target: ProviderProtocol,
    nested: bool,
) -> Result<(), MediaError> {
    if let ImageSource::Url { url, detail } = source
        && url.starts_with("data:")
    {
        let (mime, _) = parse_data_url(url)
            .ok_or("Image data URL must contain a MIME type and Base64 bytes.")?;
        let media_type = mime.to_owned();
        let comma_pos = url
            .find(',')
            .expect("parse_data_url verified comma delimiter");
        let mut owned_url = std::mem::take(url);
        owned_url.drain(..=comma_pos);
        metadata.detail = detail.take().or(metadata.detail.take());
        *source = ImageSource::Base64 {
            media_type,
            data: owned_url,
        };
    }
    if matches!(source, ImageSource::Base64 { .. }) {
        metadata.resource = None;
    }
    check_resource(metadata, target)?;
    match source {
        ImageSource::Base64 { media_type, data } => {
            validate_image_base64(media_type, data, metadata, target)
        }
        ImageSource::Url { url, .. } => validate_image_url(url, metadata, target, nested),
        ImageSource::FileId { .. } => {
            if !resource_matches(metadata, target) {
                return Err("Image file_id has no compatible provider provenance.".into());
            }
            if matches!(
                target,
                ProviderProtocol::ChatCompletion | ProviderProtocol::Gemini
            ) {
                return Err(MediaError::capability(
                    "This target has no image file_id carrier. Supply bytes or a public image URL.",
                ));
            }
            Ok(())
        }
    }
}

fn validate_file_base64(
    source: &mut FileSource,
    metadata: &MediaMetadata,
    target: ProviderProtocol,
) -> Result<(), MediaError> {
    let FileSource::Base64 { media_type, data } = source else {
        return Ok(());
    };
    validate_base64(data)?;
    if mime_essence(media_type) == "application/octet-stream" || media_type.is_empty() {
        *media_type = infer_mime(data, metadata.filename.as_deref());
    }
    let mime = mime_essence(media_type);
    let compat_alias = matches!(
        mime.as_str(),
        "video/audio/s16le" | "video/audio/wav" | "video/text/timestamp"
    );
    if mime == "application/octet-stream"
        || (!compat_alias && media_type.parse::<mime::Mime>().is_err())
    {
        return Err("File MIME type is unknown. Supply a MIME-bearing data URL or a filename with a supported extension.".into());
    }
    if target == ProviderProtocol::Messages && mime == "application/pdf" {
        *media_type = "application/pdf".into();
        return Ok(());
    }
    if target == ProviderProtocol::Messages {
        if is_text_mime(media_type) {
            *source = FileSource::Text {
                text: decode_text(data)?,
            };
            return Ok(());
        }
        return Err(MediaError::TargetCapability(format!(
            "Messages does not support {media_type} as a document. Supply PDF or UTF-8 text."
        )));
    }
    if (is_audio_mime(media_type) || mime.starts_with("video/"))
        && target != ProviderProtocol::Gemini
    {
        return Err(MediaError::TargetCapability(format!(
            "The target does not support {media_type} as a file input."
        )));
    }
    if target == ProviderProtocol::Gemini
        && !(matches!(mime.as_str(), "application/pdf" | "application/rtf")
            || is_text_mime(media_type)
            || is_audio_mime(media_type)
            || mime.starts_with("video/")
            || mime.starts_with("image/"))
    {
        return Err(MediaError::TargetCapability(format!(
            "Gemini does not support file MIME type {media_type}. Convert the document first."
        )));
    }
    Ok(())
}

pub(super) fn file(
    source: &mut FileSource,
    metadata: &mut MediaMetadata,
    target: ProviderProtocol,
    nested: bool,
    openrouter_chat: bool,
) -> Result<(), MediaError> {
    if matches!(source, FileSource::Text { .. } | FileSource::Base64 { .. }) {
        metadata.resource = None;
    }
    check_resource(metadata, target)?;
    match source {
        FileSource::Base64 { .. } => {
            validate_file_base64(source, metadata, target)?;
            // Gemini can carry a Messages document title on the blob itself. Do not
            // concatenate that filename into the surrounding tool output text.
            if target == ProviderProtocol::Gemini && metadata.filename.is_none() {
                metadata.filename = metadata.document_title.take();
            }
        }
        FileSource::Url { url } => {
            check_url(url, metadata, target)?;
            if (target == ProviderProtocol::ChatCompletion && !openrouter_chat)
                || (nested
                    && target == ProviderProtocol::Gemini
                    && !resource_matches(metadata, target))
            {
                return Err(MediaError::capability(
                    "This target requires file bytes for this file URL. Supply Base64 data.",
                ));
            }
            if target == ProviderProtocol::Messages {
                let mime = metadata.media_type.clone().or_else(|| {
                    reqwest::Url::parse(url).ok().and_then(|url| {
                        mime_guess::from_path(url.path())
                            .first_raw()
                            .map(str::to_owned)
                    })
                });
                if mime.as_deref().map(mime_essence).as_deref() != Some("application/pdf") {
                    return Err(MediaError::capability(
                        "Messages URL documents require a known PDF MIME type. Supply PDF bytes when the URL type is unknown.",
                    ));
                }
            }
        }
        FileSource::FileId { .. } => {
            if !resource_matches(metadata, target) {
                return Err(
                    "File ID has no compatible provider provenance. Supply file bytes.".into(),
                );
            }
            if target == ProviderProtocol::Gemini {
                return Err(MediaError::capability(
                    "Gemini does not support this file_id carrier.",
                ));
            }
        }
        FileSource::Content { .. } if target == ProviderProtocol::Messages => {
            *source = messages_document_content(source, metadata)?;
        }
        FileSource::Content { .. } => {
            bound_document_parts(source, metadata)?;
        }
        FileSource::Text { .. } => {}
    }
    Ok(())
}

/// A compound document re-encoded as native Messages document `content` blocks.
fn messages_document_content(
    source: &FileSource,
    metadata: &MediaMetadata,
) -> Result<FileSource, MediaError> {
    let parts = prepare_tool_result_content(
        &bound_document_parts(source, metadata)?,
        ProviderProtocol::Messages,
    )?;
    let content = parts
        .into_iter()
        .map(|part| match part {
            ToolResultContent::Text {
                text, extra_body, ..
            } => {
                let mut obj: serde_json::Map<String, Value> = extra_body
                    .into_iter()
                    .filter(|(key, _)| !is_internal_key(key))
                    .collect();
                obj.insert("type".into(), json!("text"));
                obj.insert("text".into(), json!(text));
                Value::Object(obj)
            }
            ToolResultContent::Image {
                source, extra_body, ..
            } => {
                let source = match source {
                    ImageSource::Url { url, .. } => json!({"type":"url", "url":url}),
                    ImageSource::Base64 { media_type, data } => {
                        json!({"type":"base64", "media_type":media_type, "data":data})
                    }
                    ImageSource::FileId { file_id, .. } => {
                        json!({"type":"file", "file_id":file_id})
                    }
                };
                let mut obj = serde_json::Map::new();
                obj.extend(
                    extra_body
                        .into_iter()
                        .filter(|(key, _)| !is_internal_key(key)),
                );
                obj.insert("type".into(), json!("image"));
                obj.insert("source".into(), source);
                Value::Object(obj)
            }
            _ => unreachable!(),
        })
        .collect();
    Ok(FileSource::Content { content })
}

fn document_parts(source: &FileSource) -> Result<Vec<ToolResultContent>, String> {
    match source {
        FileSource::Text { text } => Ok(vec![ToolResultContent::Text {
            text: text.clone(),
            extra_body: Default::default(),
            cache_breakpoint: None,
        }]),
        FileSource::Content { content } => content
            .iter()
            .map(|part| {
                let obj = part
                    .as_object()
                    .ok_or("Document content blocks must be objects.")?;
                match obj.get("type").and_then(Value::as_str) {
                    Some("text") => Ok(ToolResultContent::Text {
                        text: obj
                            .get("text")
                            .and_then(Value::as_str)
                            .ok_or("Document text is missing.")?
                            .into(),
                        extra_body: decode::split_extra(obj, &["type", "text"]),
                        cache_breakpoint: None,
                    }),
                    Some("image") | Some("image_url") | Some("input_image") => {
                        match decode::parse_image_node_from_obj(obj, OrdinaryRole::User)
                            .ok_or("Document image is invalid.")?
                        {
                            Node::Image {
                                source,
                                metadata,
                                extra_body,
                                ..
                            } => Ok(ToolResultContent::Image {
                                source,
                                metadata,
                                extra_body,
                            }),
                            _ => unreachable!(),
                        }
                    }
                    _ => Err("The compound document contains an unsupported content block.".into()),
                }
            })
            .collect(),
        _ => Err("Expected a text or compound document.".into()),
    }
}

pub(in crate::urp) fn document_resource(source: &FileSource) -> Option<MediaResource> {
    document_parts(source)
        .ok()?
        .into_iter()
        .find_map(|part| match part {
            ToolResultContent::Image { metadata, .. } => metadata.resource,
            _ => None,
        })
}

pub(super) fn bound_document_parts(
    source: &FileSource,
    metadata: &MediaMetadata,
) -> Result<Vec<ToolResultContent>, String> {
    let mut parts = document_parts(source)?;
    for part in &mut parts {
        if let ToolResultContent::Image {
            metadata: child, ..
        } = part
            && let Some(resource) = &mut child.resource
        {
            let parent = metadata
                .resource
                .as_ref()
                .ok_or("Compound document has no source provenance for its private media.")?;
            if !protocol_matches(resource.protocol, parent.protocol) {
                return Err(
                    "Compound document media belongs to a different source protocol.".into(),
                );
            }
            resource.provider_id = parent.provider_id.clone();
            resource.channel_id = parent.channel_id.clone();
            resource.credential_scope = parent.credential_scope.clone();
        }
    }
    Ok(parts)
}

/// The entries that replace a `Text` or `Content` document on a target without such a source.
/// Native markers inside the source do not survive as unknown fields, and the document's own
/// marker moves to the last entry (CB-16).
pub(super) fn expanded_document_parts(
    source: &FileSource,
    metadata: &MediaMetadata,
) -> Result<Vec<ToolResultContent>, String> {
    let mut parts = bound_document_parts(source, metadata)?;
    for part in &mut parts {
        let extra_body = part.extra_body_mut();
        extra_body.remove("cache_control");
        extra_body.remove("prompt_cache_breakpoint");
    }
    if let Some(slot) = parts
        .last_mut()
        .and_then(ToolResultContent::cache_breakpoint_mut)
    {
        slot.clone_from(&metadata.cache_breakpoint);
    }
    Ok(parts)
}

pub(super) fn document_prefix(metadata: &MediaMetadata) -> Option<ToolResultContent> {
    let mut text = [
        metadata.document_title.as_deref(),
        metadata.document_context.as_deref(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("\n");
    if !text.is_empty() {
        text.push('\n');
    }
    (!text.is_empty()).then_some(ToolResultContent::Text {
        text,
        extra_body: Default::default(),
        cache_breakpoint: None,
    })
}

pub(super) fn check_position(
    prepared: Result<(), MediaError>,
    unsupported: Option<&str>,
) -> Result<(), MediaError> {
    match (prepared, unsupported) {
        (Err(error @ MediaError::Invalid(_)), _) => Err(error),
        (_, Some(message)) => Err(MediaError::capability(message)),
        (prepared, None) => prepared,
    }
}
