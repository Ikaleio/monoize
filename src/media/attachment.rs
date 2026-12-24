//! Media that stands next to the text of a decision or an embedding.

use super::bytes::{essence, infer_mime, is_base64, parse_data_url};
use crate::urp::Medium;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub struct Attachment {
    pub medium: Medium,
    pub content: Content,
    /// Absent when neither the client nor the content tells.
    pub media_type: Option<String>,
    /// The resolution of an image, by its OpenAI name.
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    /// An address that the provider opens itself.
    Url(String),
    /// Standard padded Base64.
    Inline(String),
}

/// The parts of Chat Completions that hold media and their relatives at OpenRouter: the type, which
/// also names the object inside, the member with the content, and the medium.
const PARTS: [(&str, &str, Medium); 6] = [
    ("image_url", "url", Medium::Image),
    ("input_audio", "data", Medium::Audio),
    ("video_url", "url", Medium::Video),
    ("input_video", "data", Medium::Video),
    ("file", "file_data", Medium::Document),
    ("input_file", "data", Medium::Document),
];

impl Attachment {
    pub fn inline(
        medium: Medium,
        data: &str,
        media_type: Option<String>,
    ) -> Result<Self, &'static str> {
        if data.is_empty() || !is_base64(data) {
            return Err("must be Base64");
        }
        Ok(Self {
            medium,
            media_type: media_type.or_else(|| infer_mime(data, None).map(str::to_owned)),
            content: Content::Inline(data.to_owned()),
            detail: None,
        })
    }

    /// Reads an address, which can be a data URL.
    pub fn at(medium: Medium, url: &str) -> Result<Self, &'static str> {
        if let Some((media_type, data)) = parse_data_url(url) {
            return Self::inline(medium, data, Some(media_type.to_owned()));
        }
        let address = reqwest::Url::parse(url).ok();
        let address = address
            .filter(|address| matches!(address.scheme(), "http" | "https"))
            .ok_or("must be a web address or a Base64 data URL")?;
        Ok(Self {
            medium,
            media_type: infer_mime("", Some(address.path())).map(str::to_owned),
            content: Content::Url(url.to_owned()),
            detail: None,
        })
    }

    /// Reads a content part. `None` when the value is not a part with media.
    pub fn from_part(part: &Value) -> Option<Result<Self, String>> {
        let kind = part.get("type")?.as_str()?;
        let (_, key, medium) = PARTS.into_iter().find(|(name, ..)| *name == kind)?;
        let member = |name: &str| part.get(kind)?.get(name)?.as_str();
        let Some(content) = member(key) else {
            return Some(Err(format!("{kind}.{key} must be a string")));
        };
        let read = match member("format") {
            Some(format) if !content.contains(':') => {
                Self::inline(medium, content, Some(media_type(medium, format)))
            }
            _ => Self::at(medium, content),
        };
        Some(
            read.map(|attachment| Self {
                detail: member("detail").map(str::to_owned),
                ..attachment
            })
            .map_err(|message| format!("{kind}.{key} {message}")),
        )
    }

    /// Whether a part with media stands anywhere inside of the value.
    pub fn is_inside(value: &Value) -> bool {
        match value {
            Value::Array(items) => items.iter().any(Self::is_inside),
            Value::Object(members) => {
                Self::from_part(value).is_some() || members.values().any(Self::is_inside)
            }
            _ => false,
        }
    }

    /// The address, or a data URL.
    pub fn url(&self) -> String {
        match &self.content {
            Content::Url(url) => url.clone(),
            Content::Inline(data) => {
                let media_type = self.media_type.as_deref();
                let media_type = media_type.unwrap_or("application/octet-stream");
                format!("data:{media_type};base64,{data}")
            }
        }
    }

    /// The short name of the media type, such as `mp3`.
    pub fn format(&self) -> Option<String> {
        let media_type = essence(self.media_type.as_deref()?);
        let (_, name) = media_type.split_once('/')?;
        Some(match (self.medium, name) {
            (Medium::Audio, "mpeg") => "mp3".to_owned(),
            _ => name.trim_start_matches("x-").to_owned(),
        })
    }
}

fn media_type(medium: Medium, format: &str) -> String {
    match (medium, format) {
        (Medium::Audio, "mp3") => "audio/mpeg".to_owned(),
        (Medium::Audio, "mp4") => "audio/m4a".to_owned(),
        (Medium::Audio, "aif") => "audio/aiff".to_owned(),
        (Medium::Audio, format) => format!("audio/{format}"),
        (Medium::Video, format) => format!("video/{format}"),
        (Medium::Image, format) => format!("image/{format}"),
        (Medium::Document, format) => format!("application/{format}"),
    }
}
