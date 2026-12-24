//! Media that no provider reads.
//!
//! What only some providers refuse is up to the codec of the target, which returns
//! [`Unsupported`](crate::urp::Unsupported), so that the gateway tries another channel.

use super::bytes::{essence, infer_mime};
use super::spots::media_of;
use crate::error::AppError;
use crate::urp::{Media, Medium, Request, Source};
use axum::http::StatusCode;

/// Why a request cannot go to any provider. The client sees the message.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Refused(pub String);

impl From<Refused> for AppError {
    fn from(refused: Refused) -> Self {
        AppError::new(StatusCode::BAD_REQUEST, "unsupported_media", refused.0)
    }
}

/// Types that are not in the form `type/subtype`, but that Gemini accepts.
const ODD_TYPES: [&str; 3] = [
    "video/audio/s16le",
    "video/audio/wav",
    "video/text/timestamp",
];

pub fn request(request: &Request) -> Result<(), Refused> {
    for media in media_of(&request.tools, &request.input.nodes) {
        let checked = match &media.source {
            Source::Url { url } => check_address(url, media),
            Source::Inline { data } => check_type(data, media),
            Source::File { .. } | Source::Text { .. } | Source::Blocks { .. } => Ok(()),
        };
        checked.map_err(Refused)?;
    }
    Ok(())
}

fn check_address(url: &str, media: &Media) -> Result<(), String> {
    let parsed = reqwest::Url::parse(url).map_err(|_| "Media URL is invalid.")?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("The target does not support this media URL scheme.".into());
    }
    let named = media.media_type.as_deref();
    if media.medium == Medium::Image && named.is_some_and(|name| !is_well_formed(name)) {
        return Err("Image MIME type is invalid.".into());
    }
    Ok(())
}

fn check_type(data: &str, media: &Media) -> Result<(), String> {
    let named = media.media_type.as_deref().unwrap_or_default();
    match media.medium {
        Medium::Image => {
            let name = match named {
                "" => infer_mime(data, None).unwrap_or("application/octet-stream"),
                named if is_well_formed(named) => named,
                _ => return Err("Image MIME type is invalid.".into()),
            };
            let name = essence(name);
            if matches!(&*name, "application/octet-stream" | "image/unknown") {
                return Err(format!(
                    "The target does not support image MIME type {name}. Convert the image bytes first."
                ));
            }
        }
        // An answer does not name the type of its speech, and a client sends it back as it was.
        Medium::Audio if named.is_empty() && media.generated.is_some() => {}
        Medium::Audio => {
            let name = match named {
                "" => infer_mime(data, None).unwrap_or_default(),
                named => named,
            };
            let is_audio = essence(name).starts_with("audio/") && is_well_formed(name);
            if !is_audio || essence(name) == "audio/unknown" {
                return Err(
                    "Audio format is unknown. Supply the actual format before conversion.".into(),
                );
            }
        }
        Medium::Video | Medium::Document => {
            let known = match &*essence(named) {
                "" | "application/octet-stream" => {
                    infer_mime(data, media.filename.as_deref()).is_some()
                }
                _ => is_well_formed(named),
            };
            if !known {
                return Err("File MIME type is unknown. Supply a MIME-bearing data URL or a filename with a supported extension.".into());
            }
        }
    }
    Ok(())
}

fn is_well_formed(media_type: &str) -> bool {
    media_type.parse::<mime::Mime>().is_ok() || ODD_TYPES.contains(&&*essence(media_type))
}
