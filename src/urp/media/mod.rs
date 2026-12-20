mod prepare;
mod validate;

pub(crate) use prepare::validate_image_markup;
pub use prepare::{
    prepare_nodes, prepare_nodes_owned, prepare_request, prepare_request_in_place,
    prepare_tool_result_content,
};
pub(super) use validate::document_resource;

use super::*;
use crate::urp::encode::openai_chat::ChatDialect;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::json;

#[derive(Debug, Clone, thiserror::Error)]
pub enum MediaError {
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    TargetCapability(String),
}

impl MediaError {
    pub(crate) fn capability(message: &str) -> Self {
        Self::TargetCapability(message.to_owned())
    }

    pub fn message(&self) -> &str {
        match self {
            Self::Invalid(message) | Self::TargetCapability(message) => message,
        }
    }
}

impl From<String> for MediaError {
    fn from(message: String) -> Self {
        Self::Invalid(message)
    }
}

impl From<&str> for MediaError {
    fn from(message: &str) -> Self {
        Self::Invalid(message.to_owned())
    }
}

impl From<MediaError> for String {
    fn from(error: MediaError) -> Self {
        match error {
            MediaError::Invalid(message) | MediaError::TargetCapability(message) => message,
        }
    }
}

#[derive(Clone, Copy)]
pub enum MediaTarget {
    Protocol(ProviderProtocol),
    Chat(ChatDialect),
    GeminiResponse,
}

impl MediaTarget {
    pub(super) fn protocol(self) -> ProviderProtocol {
        match self {
            Self::Protocol(protocol) => protocol,
            Self::Chat(_) => ProviderProtocol::ChatCompletion,
            Self::GeminiResponse => ProviderProtocol::Gemini,
        }
    }

    pub(super) fn openrouter_chat(self) -> bool {
        matches!(self, Self::Chat(ChatDialect::OpenRouter))
    }
}

impl From<ProviderProtocol> for MediaTarget {
    fn from(protocol: ProviderProtocol) -> Self {
        Self::Protocol(protocol)
    }
}

pub fn error_body(message: &str) -> Value {
    json!({"error":{"type":"invalid_request_error","code":"unsupported_media","message":message}})
}

pub fn audio_mime_for_format(format: &str) -> Option<&'static str> {
    Some(match format {
        "wav" => "audio/wav",
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "opus" => "audio/opus",
        "aac" => "audio/aac",
        "pcm16" => "audio/pcm;rate=24000",
        _ => return None,
    })
}

pub fn mime_essence(mime: &str) -> String {
    mime.split(';')
        .next()
        .unwrap_or(mime)
        .trim()
        .to_ascii_lowercase()
}

pub fn is_audio_mime(mime: &str) -> bool {
    let mime = mime_essence(mime);
    mime.starts_with("audio/") || matches!(mime.as_str(), "video/audio/s16le" | "video/audio/wav")
}

/// Responses carries a raw PCM rate in `format`, not in the data URL's MIME type.
pub(crate) fn responses_audio_format(media_type: &str) -> Option<(&'static str, Option<u32>)> {
    let mime = match media_type.split(';').next()?.trim() {
        "audio/wav" | "audio/x-wav" | "video/audio/wav" => "audio/wav",
        "audio/mpeg" | "audio/mp3" => "audio/mpeg",
        "audio/m4a" | "audio/mp4" => "audio/mp4",
        "audio/ogg" => "audio/ogg",
        "audio/webm" => "audio/webm",
        "audio/pcm" => {
            let parsed = media_type.parse::<mime::Mime>().ok()?;
            let rate = parsed.get_param("rate")?.as_str().parse().ok()?;
            return (8_000..=48_000)
                .contains(&rate)
                .then_some(("audio/pcm", Some(rate)));
        }
        _ => return None,
    };
    Some((mime, None))
}

pub fn is_text_mime(mime: &str) -> bool {
    let mime = mime_essence(mime);
    mime.starts_with("text/")
        || matches!(
            mime.as_str(),
            "application/json"
                | "application/xml"
                | "application/javascript"
                | "application/x-javascript"
                | "application/x-typescript"
                | "application/x-python-code"
                | "application/x-ipynb+json"
                | "application/sql"
                | "application/yaml"
        )
}

pub fn decode_text(data: &str) -> Result<String, String> {
    if crate::payload::has_large_text(data) {
        return crate::payload::spool_utf8(base64_reader(data)?)
            .map_err(|error| format!("Cannot decode the document as UTF-8: {error}"));
    }
    String::from_utf8(
        STANDARD
            .decode(data)
            .map_err(|_| "Media data must contain valid raw Base64 bytes.")?,
    )
    .map_err(|_| "The document is not valid UTF-8 text.".into())
}

pub(crate) fn base64_reader(data: &str) -> Result<impl std::io::Read + Send + '_, String> {
    let reader = crate::payload::text_reader(data).map_err(|error| error.to_string())?;
    Ok(base64::read::DecoderReader::new(reader, &STANDARD))
}

pub(crate) fn validate_base64(data: &str) -> Result<(), String> {
    if crate::payload::is_validated_base64(data) == Some(true) {
        return Ok(());
    }
    if !crate::payload::has_large_text(data)
        && crate::payload::validate_base64_bytes(data.as_bytes())
    {
        return Ok(());
    }
    std::io::copy(&mut base64_reader(data)?, &mut std::io::sink())
        .map(|_| ())
        .map_err(|error| format!("Media data must contain valid raw Base64 bytes: {error}"))
}

pub fn parse_data_url(url: &str) -> Option<(&str, &str)> {
    let (header, data) = url.strip_prefix("data:")?.split_once(',')?;
    let mime = header.strip_suffix(";base64")?;
    (!mime.is_empty()).then_some((mime, data))
}

pub fn infer_mime(data: &str, filename: Option<&str>) -> String {
    use std::io::Read;
    let mut bytes = Vec::with_capacity(64);
    if let Ok(reader) = base64_reader(data)
        && reader.take(64).read_to_end(&mut bytes).is_ok()
    {
        let mime = if bytes.starts_with(b"%PDF-") {
            Some("application/pdf")
        } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some("image/png")
        } else if bytes.starts_with(b"\xff\xd8\xff") {
            Some("image/jpeg")
        } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
            Some("image/gif")
        } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
            Some("image/webp")
        } else if bytes.starts_with(&[0xff, 0x0a])
            || bytes.starts_with(b"\x00\x00\x00\x0cJXL \r\n\x87\x0a")
        {
            Some("image/jxl")
        } else if let Some(isobmff_mime) = detect_isobmff_image_mime(&bytes) {
            Some(isobmff_mime)
        } else if bytes.starts_with(b"BM") {
            Some("image/bmp")
        } else if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
            Some("image/tiff")
        } else if bytes.starts_with(b"qoif") {
            Some("image/qoi")
        } else if bytes.starts_with(&[0x00, 0x00, 0x01, 0x00]) {
            Some("image/x-icon")
        } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE") {
            Some("audio/wav")
        } else if bytes.starts_with(b"fLaC") {
            Some("audio/flac")
        } else if bytes.starts_with(b"ID3") {
            Some("audio/mpeg")
        } else {
            None
        };
        if let Some(mime) = mime {
            return mime.into();
        }
    }
    filename
        .and_then(|name| mime_guess::from_path(name).first_raw())
        .unwrap_or("application/octet-stream")
        .into()
}

pub(crate) fn detect_isobmff_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() < 12 || &bytes[4..8] != b"ftyp" {
        return None;
    }
    let box_size = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    let end = box_size.min(bytes.len()).min(128);
    let classify = |brand: &[u8]| match brand {
        b"avif" | b"avis" => Some("image/avif"),
        b"heic" | b"heix" | b"hevc" | b"hevx" | b"heim" | b"heis" | b"hevm" | b"hevs" => {
            Some("image/heic")
        }
        b"mif1" | b"msf1" => Some("image/heif"),
        _ => None,
    };
    if let Some(mime) = classify(&bytes[8..12]) {
        return Some(mime);
    }
    let mut is_heif = false;
    if end >= 16 {
        for brand in bytes[16..end].as_chunks::<4>().0 {
            match classify(brand) {
                Some("image/avif") => return Some("image/avif"),
                Some("image/heic") => return Some("image/heic"),
                Some("image/heif") => is_heif = true,
                _ => {}
            }
        }
    }
    is_heif.then_some("image/heif")
}

pub fn resource_for_url(url: &str) -> Option<MediaResource> {
    if url.len() >= 5 && url.as_bytes()[..5].eq_ignore_ascii_case(b"data:") {
        return None;
    }
    let parsed = reqwest::Url::parse(url).ok()?;
    let private = parsed.scheme() == "gs"
        || (parsed.host_str() == Some("generativelanguage.googleapis.com")
            && parsed.path().contains("/files/"));
    private.then_some(MediaResource {
        protocol: ProviderProtocol::Gemini,
        provider_id: None,
        channel_id: None,
        credential_scope: None,
    })
}

pub fn resource_matches(metadata: &MediaMetadata, target: ProviderProtocol) -> bool {
    metadata
        .resource
        .as_ref()
        .is_some_and(|resource| protocol_matches(resource.protocol, target))
}

pub fn protocol_matches(source: ProviderProtocol, target: ProviderProtocol) -> bool {
    source == target
        || (matches!(
            source,
            ProviderProtocol::Responses
                | ProviderProtocol::ChatCompletion
                | ProviderProtocol::OpenaiImage
        ) && matches!(
            target,
            ProviderProtocol::Responses
                | ProviderProtocol::ChatCompletion
                | ProviderProtocol::OpenaiImage
        ))
}

fn visit_file_resources(
    source: &FileSource,
    metadata: &MediaMetadata,
    resources: &mut Vec<MediaResource>,
) -> Result<(), String> {
    match source {
        FileSource::FileId { .. } => resources.push(
            metadata
                .resource
                .clone()
                .ok_or("File ID has no source provenance.")?,
        ),
        FileSource::Url { url } => {
            visit_url_resources(url, metadata, resources)?;
        }
        FileSource::Content { .. } => {
            for part in validate::bound_document_parts(source, metadata)? {
                visit_part_resources(&part, resources)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn visit_url_resources(
    url: &str,
    metadata: &MediaMetadata,
    resources: &mut Vec<MediaResource>,
) -> Result<(), String> {
    if resource_for_url(url).is_some() && metadata.resource.is_none() {
        return Err("Private media URL has no source provenance.".into());
    }
    resources.extend(metadata.resource.clone());
    Ok(())
}

fn visit_image_resources(
    source: &ImageSource,
    metadata: &MediaMetadata,
    resources: &mut Vec<MediaResource>,
) -> Result<(), String> {
    match source {
        ImageSource::FileId { .. } => resources.push(
            metadata
                .resource
                .clone()
                .ok_or("Image file ID has no source provenance.")?,
        ),
        ImageSource::Url { url, .. } => {
            visit_url_resources(url, metadata, resources)?;
        }
        _ => {}
    }
    Ok(())
}

fn visit_part_resources(
    part: &ToolResultContent,
    resources: &mut Vec<MediaResource>,
) -> Result<(), String> {
    match part {
        ToolResultContent::Image {
            source, metadata, ..
        } => visit_image_resources(source, metadata, resources)?,
        ToolResultContent::File {
            source, metadata, ..
        } => visit_file_resources(source, metadata, resources)?,
        _ => {}
    }
    Ok(())
}

pub fn resources(nodes: &[Node]) -> Result<Vec<MediaResource>, String> {
    let mut resources = Vec::new();
    for node in nodes {
        match node {
            Node::Image {
                source, metadata, ..
            } => visit_image_resources(source, metadata, &mut resources)?,
            Node::File {
                source, metadata, ..
            } => visit_file_resources(source, metadata, &mut resources)?,
            Node::Audio {
                source: AudioSource::Url { url },
                metadata,
                ..
            } => visit_url_resources(url, metadata, &mut resources)?,
            Node::ToolResult { content, .. } => {
                for part in content {
                    visit_part_resources(part, &mut resources)?;
                }
            }
            _ => {}
        }
    }
    Ok(resources)
}

pub fn resource_matches_scope(resource: &MediaResource, target: &MediaResource) -> bool {
    protocol_matches(resource.protocol, target.protocol)
        && resource
            .provider_id
            .as_ref()
            .is_none_or(|id| target.provider_id.as_ref() == Some(id))
        && resource
            .channel_id
            .as_ref()
            .is_none_or(|id| target.channel_id.as_ref() == Some(id))
        && resource
            .credential_scope
            .as_ref()
            .is_none_or(|id| target.credential_scope.as_ref() == Some(id))
}

fn bind_metadata(metadata: &mut MediaMetadata, target: &MediaResource) {
    if let Some(resource) = &mut metadata.resource {
        if !resource_matches_scope(resource, target) {
            return;
        }
        resource.provider_id = target.provider_id.clone();
        resource.channel_id = target.channel_id.clone();
        resource.credential_scope = target.credential_scope.clone();
    }
}

fn bind_image_resource(source: &ImageSource, metadata: &mut MediaMetadata, target: &MediaResource) {
    match source {
        ImageSource::Url { .. } | ImageSource::FileId { .. } => bind_metadata(metadata, target),
        ImageSource::Base64 { .. } => metadata.resource = None,
    }
}

fn bind_file_resource(source: &FileSource, metadata: &mut MediaMetadata, target: &MediaResource) {
    match source {
        FileSource::Url { .. } | FileSource::FileId { .. } => bind_metadata(metadata, target),
        FileSource::Content { .. } => {
            let mut children = Vec::new();
            if visit_file_resources(source, metadata, &mut children).is_ok() {
                metadata.resource = children.into_iter().next();
                bind_metadata(metadata, target);
            }
        }
        _ => metadata.resource = None,
    }
}

pub fn bind_resources(nodes: &mut [Node], target: &MediaResource) {
    for node in nodes {
        match node {
            Node::Image {
                source, metadata, ..
            } => bind_image_resource(source, metadata, target),
            Node::File {
                source, metadata, ..
            } => bind_file_resource(source, metadata, target),
            Node::Audio {
                source: AudioSource::Url { .. },
                metadata,
                ..
            } => bind_metadata(metadata, target),
            Node::Audio { metadata, .. } => metadata.resource = None,
            Node::ToolResult { content, .. } => {
                for part in content {
                    match part {
                        ToolResultContent::Image {
                            source, metadata, ..
                        } => bind_image_resource(source, metadata, target),
                        ToolResultContent::File {
                            source, metadata, ..
                        } => bind_file_resource(source, metadata, target),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}
