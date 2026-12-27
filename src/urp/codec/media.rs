//! Spellings of inline media.
//!
//! A large Base64 text stands in the JSON as a reference to a file on disk, see
//! [`payload`](crate::payload). Whoever wrote the file also checked the text.

use super::value::{Parsed, string};
use crate::media::bytes;
use crate::urp::{Medium, Spelling};
use serde_json::Value;

/// Reads any spelling of Base64 as the standard padded one.
pub(super) fn base64(value: Value) -> Parsed<(String, Spelling)> {
    let text = string(value)?;
    if is_standard(&text) {
        return Ok((text, Spelling::Plain));
    }
    let body = text.trim_end_matches('=');
    let url_safe = body.contains(['-', '_']);
    let padded = text.len().is_multiple_of(4);
    let mut standard = String::with_capacity(body.len() + 3);
    standard.extend(body.chars().map(|letter| match letter {
        '-' => '+',
        '_' => '/',
        other => other,
    }));
    while !standard.len().is_multiple_of(4) {
        standard.push('=');
    }
    let mixed = url_safe && body.contains(['+', '/']);
    let spelling = Spelling::Base64 { url_safe, padded };
    if mixed || (!padded && body.len() != text.len()) || !is_standard(&standard) {
        return Err(Value::String(text));
    }
    Ok((standard, spelling))
}

/// Whether [`base64`] can read the text, without a copy of a standard one.
pub(super) fn is_base64(text: &str) -> bool {
    is_standard(text) || base64(Value::from(text)).is_ok()
}

fn is_standard(text: &str) -> bool {
    !text.is_empty() && bytes::is_base64(text)
}

/// Writes standard Base64 the way the native object had it.
pub(super) fn write_base64(mut data: String, spelling: Option<&Spelling>) -> String {
    let Some(Spelling::Base64 { url_safe, padded }) = spelling else {
        return data;
    };
    if !padded {
        data.truncate(data.trim_end_matches('=').len());
    }
    if *url_safe {
        data = data.replace('+', "-").replace('/', "_");
    }
    data
}

/// Splits a Base64 data URL into its media type and its data. Returns any other URL unchanged.
pub(in crate::urp) fn split_data_url(mut url: String) -> Result<(Option<String>, String), String> {
    const MARK: &str = ";base64,";
    let Some(rest) = url.strip_prefix("data:") else {
        return Err(url);
    };
    let Some(end) = rest.find(MARK) else {
        return Err(url);
    };
    let start = "data:".len() + end + MARK.len();
    if !is_standard(&url[start..]) {
        return Err(url);
    }
    let media_type = (end > 0).then(|| rest[..end].to_owned());
    url.drain(..start);
    Ok((media_type, url))
}

pub(in crate::urp) fn data_url(media_type: Option<&str>, mut data: String) -> String {
    let prefix = format!("data:{};base64,", media_type.unwrap_or_default());
    if data.capacity() - data.len() >= prefix.len() {
        data.insert_str(0, &prefix);
        return data;
    }
    // Cloned media has no headroom. Growing then shifting it would copy the
    // attachment twice and leave up to another attachment's worth of capacity.
    let mut url = String::with_capacity(prefix.len() + data.len());
    url.push_str(&prefix);
    url.push_str(&data);
    url
}

pub(super) fn medium_of(media_type: &str) -> Medium {
    match media_type.split('/').next() {
        Some("image") => Medium::Image,
        Some("audio") => Medium::Audio,
        Some("video") => Medium::Video,
        _ => Medium::Document,
    }
}
