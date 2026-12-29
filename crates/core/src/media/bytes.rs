//! What the bytes of media tell, and what a media type means.
//!
//! A large Base64 text can be a reference to a file on disk, see [`payload`](crate::payload).
//! Every function here reads through such a reference.

use crate::payload;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use std::borrow::Cow;
use std::io::{self, Read};

/// The media type that the first bytes show, or else the one behind the file extension.
pub fn infer_mime(data: &str, filename: Option<&str>) -> Option<&'static str> {
    let mut head = Vec::with_capacity(64);
    let read = reader(data).and_then(|bytes| bytes.take(64).read_to_end(&mut head));
    read.ok()
        .and_then(|_| sniff(&head))
        .or_else(|| mime_guess::from_path(filename?).first_raw())
}

pub(super) fn sniff(bytes: &[u8]) -> Option<&'static str> {
    const MARKS: [(&[u8], &str); 18] = [
        (b"%PDF-", "application/pdf"),
        (b"\x89PNG\r\n\x1a\n", "image/png"),
        (b"\xff\xd8\xff", "image/jpeg"),
        (b"GIF87a", "image/gif"),
        (b"GIF89a", "image/gif"),
        (b"\xff\x0a", "image/jxl"),
        (b"\x00\x00\x00\x0cJXL \r\n\x87\x0a", "image/jxl"),
        (b"BM", "image/bmp"),
        (b"II*\0", "image/tiff"),
        (b"MM\0*", "image/tiff"),
        (b"qoif", "image/qoi"),
        (b"\x00\x00\x01\x00", "image/x-icon"),
        (b"fLaC", "audio/flac"),
        (b"ID3", "audio/mpeg"),
        (b"\xff\xfb", "audio/mpeg"),
        (b"\xff\xf3", "audio/mpeg"),
        (b"\xff\xf2", "audio/mpeg"),
        (b"OggS", "audio/ogg"),
    ];
    // Pictures and recordings share the start of a RIFF file.
    if bytes.starts_with(b"RIFF") {
        return match bytes.get(8..12)? {
            b"WEBP" => Some("image/webp"),
            b"WAVE" => Some("audio/wav"),
            _ => None,
        };
    }
    MARKS
        .iter()
        .find(|(mark, _)| bytes.starts_with(mark))
        .map(|(_, media_type)| *media_type)
        .or_else(|| isobmff_image(bytes))
}

/// The type of an image in the container that HEIC and AVIF share. Its brands tell them apart.
fn isobmff_image(bytes: &[u8]) -> Option<&'static str> {
    if bytes.get(4..8)? != b"ftyp" {
        return None;
    }
    let size = u32::from_be_bytes(*bytes.first_chunk()?) as usize;
    let classify = |brand: &[u8]| match brand {
        b"avif" | b"avis" => Some("image/avif"),
        b"heic" | b"heix" | b"hevc" | b"hevx" | b"heim" | b"heis" | b"hevm" | b"hevs" => {
            Some("image/heic")
        }
        b"mif1" | b"msf1" => Some("image/heif"),
        _ => None,
    };
    if let Some(major) = classify(bytes.get(8..12)?) {
        return Some(major);
    }
    let end = size.min(bytes.len()).min(128);
    let mut found = None;
    for brand in bytes.get(16..end)?.as_chunks::<4>().0 {
        found = classify(brand).or(found);
        // `mif1` only says that there is an image.
        if found.is_some_and(|media_type| media_type != "image/heif") {
            break;
        }
    }
    found
}

/// The type without its parameters, in small letters.
pub fn essence(media_type: &str) -> Cow<'_, str> {
    let name = media_type.split(';').next().unwrap_or_default().trim();
    if name.bytes().any(|byte| byte.is_ascii_uppercase()) {
        return Cow::Owned(name.to_ascii_lowercase());
    }
    Cow::Borrowed(name)
}

/// Whether every model that sees images reads this type.
pub fn is_common_image(media_type: &str) -> bool {
    matches!(
        &*essence(media_type),
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    )
}

/// Whether a file of this type is text that a model can read as it is.
pub fn is_text(media_type: &str) -> bool {
    let name = essence(media_type);
    name.starts_with("text/")
        || matches!(
            &*name,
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

/// The words of a text file. `None` when it is not UTF-8.
pub fn decode_text(data: &str) -> Option<String> {
    if payload::has_large_text(data) {
        return payload::spool_utf8(reader(data).ok()?).ok();
    }
    payload::literal(String::from_utf8(STANDARD.decode(data).ok()?).ok()?).ok()
}

/// The media type of the speech that a request with this `audio.format` gets. Chat answers do not
/// name it, and the bytes of raw audio do not tell.
pub fn speech_type(format: &str) -> Option<&'static str> {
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

/// Splits a Base64 data URL into its media type and its data. Does not check the data.
pub fn parse_data_url(url: &str) -> Option<(&str, &str)> {
    let (header, data) = url.strip_prefix("data:")?.split_once(',')?;
    let media_type = header.strip_suffix(";base64")?;
    (!media_type.is_empty()).then_some((media_type, data))
}

/// Whether the text is standard padded Base64.
pub fn is_base64(data: &str) -> bool {
    payload::is_validated_base64(data).unwrap_or_else(|| {
        if payload::has_large_text(data) {
            reader(data).is_ok_and(|mut bytes| io::copy(&mut bytes, &mut io::sink()).is_ok())
        } else {
            payload::validate_base64_bytes(data.as_bytes())
        }
    })
}

/// Decodes Base64 piece by piece.
pub fn reader(data: &str) -> io::Result<impl Read + Send + '_> {
    let text = payload::text_reader(data)?;
    Ok(base64::read::DecoderReader::new(text, &STANDARD))
}
