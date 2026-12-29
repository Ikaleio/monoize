//! Reads a multipart form. A large file goes to the disk on its way in.

use super::*;
use crate::payload;
use axum::extract::Multipart;
use axum::extract::multipart::{Field, MultipartError};
use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use std::io::Write;

/// The parts that hold an image, also when the client gave them no file name.
const PICTURES: [&str; 4] = ["image", "image[]", "mask", "markup"];

pub(super) async fn read(request: Request, state: &Gateway) -> AppResult<Vec<FormField>> {
    let mut form = Multipart::from_request(request, state)
        .await
        .map_err(|error| AppError::new(error.status(), "invalid_request", error.body_text()))?;
    let mut fields = Vec::new();
    while let Some(mut part) = form.next_field().await.map_err(unreadable)? {
        let name = part.name().unwrap_or_default().to_owned();
        // A name becomes the key of a member, which cannot refer to a text on disk.
        if payload::contains_prefix(name.as_bytes()) {
            return Err(limits::invalid("unsupported multipart field name"));
        }
        let filename = literal(part.file_name())?;
        let value = if filename.is_some() || PICTURES.contains(&name.as_str()) {
            FormValue::File {
                filename,
                media_type: literal(part.content_type())?,
                data: read_file(&mut part).await?,
            }
        } else {
            FormValue::Text(read_text(&mut part, &name).await?)
        };
        fields.push(FormField { name, value });
    }
    Ok(fields)
}

fn unreadable(error: MultipartError) -> AppError {
    crate::payload::body_failure(&error).unwrap_or_else(|| limits::invalid(error.to_string()))
}

async fn read_text(part: &mut Field<'_>, name: &str) -> AppResult<String> {
    let mut bytes = Vec::new();
    while let Some(chunk) = part.chunk().await.map_err(unreadable)? {
        if chunk.len() > payload::CHUNK.saturating_sub(bytes.len()) {
            let message = "multipart text field exceeds 65536 bytes";
            return Err(limits::invalid(message).with_param(name));
        }
        bytes.extend_from_slice(&chunk);
    }
    payload::literal(String::from_utf8_lossy(&bytes).into_owned()).map_err(spool_failure)
}

fn literal(text: Option<&str>) -> AppResult<Option<String>> {
    text.map(|text| payload::literal(text.to_owned()))
        .transpose()
        .map_err(spool_failure)
}

/// The bytes as Base64, or a reference to them on disk.
async fn read_file(part: &mut Field<'_>) -> AppResult<String> {
    let mut inline = Vec::new();
    let mut encoder = None;
    while let Some(chunk) = part.chunk().await.map_err(unreadable)? {
        if encoder.is_none() && inline.len() + chunk.len() > payload::CHUNK / 4 * 3 {
            let spool = payload::SpoolWriter::new().map_err(spool_failure)?;
            let mut writer = base64::write::EncoderWriter::new(spool, &BASE64_STANDARD);
            writer.write_all(&inline).map_err(spool_failure)?;
            inline.clear();
            encoder = Some(writer);
        }
        match &mut encoder {
            Some(writer) => writer.write_all(&chunk).map_err(spool_failure)?,
            None => inline.extend_from_slice(&chunk),
        }
    }
    let Some(mut writer) = encoder else {
        return Ok(BASE64_STANDARD.encode(inline));
    };
    let payload = payload::current()
        .ok_or_else(|| spool_failure(std::io::Error::other("missing payload scope")))?;
    let spool = writer.finish().and_then(|spool| spool.finish());
    Ok(payload.insert(spool.map_err(spool_failure)?))
}

fn spool_failure(error: std::io::Error) -> AppError {
    AppError::new(
        StatusCode::INSUFFICIENT_STORAGE,
        "payload_spool_failed",
        error.to_string(),
    )
}
