//! Generated images. The protocol has no block for an image that the model made, so the client gets
//! a Markdown image in a text block of its own. It sends the text back with the history, and the
//! provider that made the image then has to see an image again.

use super::write::unsupported;
use crate::payload;
use crate::urp::{
    Generated, Media, MediaUse, Medium, Source, Unsupported,
    codec::media::{data_url, split_data_url},
};
use std::io::{self, Read};

const ANSWER: &str = "Generated image";
const THOUGHT: &str = "Thought image";

/// Longer than any text in front of the data.
const HEAD: u64 = 1024;

/// The words of a block for an image: its label with the id, and with the media type where the
/// address does not tell it.
pub(super) fn write(id: Option<String>, media: Media) -> Result<String, Unsupported> {
    let Media {
        medium,
        source,
        media_type,
        thought,
        // The client shows only the picture.
        filename: _,
        title: _,
        context: _,
        detail: _,
        purpose: _,
        generated: _,
    } = media;
    if medium != Medium::Image {
        return Err(unsupported("generated media other than an image"));
    }
    let label = if thought { THOUGHT } else { ANSWER };
    let mut words = vec![label.to_owned()];
    words.extend(id);
    let address = match source {
        Source::Inline { data } => data_url(media_type.as_deref(), data),
        Source::Url { url } => {
            words.extend(media_type);
            url
        }
        Source::File { .. } | Source::Text { .. } | Source::Blocks { .. } => {
            return Err(unsupported("an image that only another provider can open"));
        }
    };
    Ok(format!("![{}]({address})", words.join(" ")))
}

/// Reads what [`write`] wrote. `None` for any other text.
pub(super) fn read(text: &str) -> Option<(Option<String>, Media)> {
    let large = payload::has_large_text(text);
    if !large && !text.starts_with("![") {
        return None;
    }
    let mut head = Vec::new();
    let mut reader = payload::text_reader(text).ok()?.take(HEAD);
    reader.read_to_end(&mut head).ok()?;
    let head = std::str::from_utf8(&head).ok()?;
    let (label, address) = head.strip_prefix("![")?.split_once("](")?;
    let (thought, words) = match label.strip_prefix(ANSWER) {
        Some(words) => (false, words),
        None => (true, label.strip_prefix(THOUGHT)?),
    };
    let mut words = words.split_whitespace();
    let mut id = words.next();
    let named = id.take_if(|word| word.contains('/')).or(words.next());
    let start = head.len() - address.len();
    let (source, media_type) = if large {
        let (media_type, _) = address.strip_prefix("data:")?.split_once(";base64,")?;
        let skip = start + "data:;base64,".len() + media_type.len();
        let data = spooled(text, skip).ok()??;
        (Source::Inline { data }, Some(media_type.to_owned()))
    } else {
        match split_data_url(text[start..].strip_suffix(')')?.to_owned()) {
            Ok((media_type, data)) => (Source::Inline { data }, media_type),
            Err(url) if url.starts_with("data:") => return None,
            Err(url) => (Source::Url { url }, named.map(str::to_owned)),
        }
    };
    let media = Media {
        medium: Medium::Image,
        source,
        media_type: media_type.filter(|kind| !kind.is_empty()),
        filename: None,
        title: None,
        context: None,
        detail: None,
        purpose: MediaUse::Content,
        generated: Some(Generated::default()),
        thought,
    };
    Some((id.map(str::to_owned), media))
}

/// The data between the first `skip` bytes and the closing bracket, as a file of its own.
fn spooled(text: &str, skip: usize) -> io::Result<Option<String>> {
    let Some(length) = payload::text_len(text).checked_sub(skip + 1) else {
        return Ok(None);
    };
    let mut reader = payload::text_reader(text)?;
    io::copy(&mut reader.by_ref().take(skip as u64), &mut io::sink())?;
    let data = payload::spool_utf8(reader.by_ref().take(length as u64))?;
    let mut end = [0];
    reader.read_exact(&mut end)?;
    Ok((end == *b")").then_some(data))
}
