//! Writes images and documents.

use super::ORIGIN;
use super::write::{Side, block, typed, unsupported};
use crate::media::bytes;
use crate::urp::{
    Layout, Losses, Media, MediaUse, Medium, Owner, Role, Source, Unsupported,
    codec::media::write_base64,
    codec::value::{Object, Put},
};
use serde_json::Map;

const PDF: &str = "application/pdf";

pub(super) fn media_block(
    media: Media,
    role: &Role,
    layout: &Layout,
    side: Side<'_>,
    losses: &mut Losses,
) -> Result<Object, Unsupported> {
    let media = if layout.is_empty() {
        readable(media)?
    } else {
        media
    };
    let Media {
        medium,
        source,
        media_type,
        filename,
        title,
        context,
        detail,
        purpose: _,
        generated: _,
        thought: _,
    } = media;
    let kind = match medium {
        Medium::Image => "image",
        Medium::Document => "document",
        Medium::Audio => return Err(unsupported("audio")),
        Medium::Video => return Err(unsupported("a video")),
    };
    match role {
        Role::System | Role::Developer => return Err(unsupported("media in the instructions")),
        Role::Assistant if layout.is_empty() => return Err(unsupported("generated media")),
        _ => {}
    }
    if detail.is_some() {
        losses.add(Owner::Node, None, "detail");
    }
    let mut from = Map::new();
    match source {
        Source::Inline { data } => {
            let spelling = layout
                .nested("source")
                .and_then(|source| source.spelling("data"));
            from.put("type", "base64");
            from.put_some("media_type", media_type);
            from.put("data", write_base64(data, spelling));
        }
        Source::Url { url } => {
            from.put("type", "url");
            from.put("url", url);
        }
        Source::File { id, scope } if scope.protocol == ORIGIN => {
            from.put("type", "file");
            from.put("file_id", id);
        }
        Source::File { .. } => return Err(unsupported("a file stored at another provider")),
        Source::Text { text } => {
            from.put("type", "text");
            from.put("media_type", media_type.as_deref().unwrap_or("text/plain"));
            from.put("data", text);
        }
        Source::Blocks { blocks } => {
            let mut content = Vec::with_capacity(blocks.len());
            for node in blocks {
                content.extend(block(node, side, losses)?);
            }
            from.put("type", "content");
            from.put("content", content);
        }
    }
    let mut object = typed(kind);
    object.put("source", from);
    if medium == Medium::Document {
        object.put_some("title", title.or(filename));
        object.put_some("context", context);
    }
    Ok(object)
}

/// Media of another protocol in a form that the provider reads: common images, PDF files and text.
fn readable(mut media: Media) -> Result<Media, Unsupported> {
    match media.purpose {
        MediaUse::EditMask | MediaUse::EditMaskWhite | MediaUse::EditMarkup => {
            return Err(unsupported("the mask of an image edit"));
        }
        MediaUse::Content | MediaUse::Markdown | MediaUse::EditBase => {}
    }
    let filename = media.filename.as_deref();
    media.source = match (media.medium, media.source) {
        (Medium::Image, source) => {
            // Some clients write `image/jpg`, and the bytes know better.
            let known = media
                .media_type
                .take_if(|kind| !bytes::is_common_image(kind));
            if media.media_type.is_none()
                && let Source::Inline { data } = &source
            {
                media.media_type = bytes::infer_mime(data, None).map(str::to_owned);
            }
            let kind = media.media_type.as_deref().or(known.as_deref());
            if kind.is_some_and(|kind| !bytes::is_common_image(kind)) {
                return Err(unsupported("an image of this type"));
            }
            source
        }
        (Medium::Document, Source::Inline { data }) => {
            let known = media
                .media_type
                .take_if(|kind| !matches!(kind.as_str(), "" | "application/octet-stream"));
            let kind = known.or_else(|| bytes::infer_mime(&data, filename).map(str::to_owned));
            let kind = kind.unwrap_or_default();
            if bytes::essence(&kind) == PDF {
                media.media_type = Some(PDF.to_owned());
                Source::Inline { data }
            } else {
                let text = bytes::is_text(&kind)
                    .then(|| bytes::decode_text(&data))
                    .flatten();
                media.media_type = None;
                Source::Text {
                    text: text.ok_or_else(|| unsupported("a document of this type"))?,
                }
            }
        }
        (Medium::Document, Source::Url { url }) => {
            let path = url.split(['?', '#']).next().unwrap_or_default();
            let is_pdf = match media.media_type.as_deref() {
                Some(kind) => bytes::essence(kind) == PDF,
                None => path.to_ascii_lowercase().ends_with(".pdf"),
            };
            if !is_pdf {
                return Err(unsupported("a document of this type"));
            }
            Source::Url { url }
        }
        (Medium::Document, Source::Text { text }) => {
            media.media_type = None;
            Source::Text { text }
        }
        (_, source) => source,
    };
    Ok(media)
}
