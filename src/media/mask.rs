//! The mask of an image edit. Gemini edits what is white, and OpenAI what is transparent.

use super::check::Refused;
use super::{bytes, pixels};
use crate::payload;
use crate::resources::memory::{self, Charge};
use crate::urp::{Kind, Media, MediaUse, Node, Protocol, Request, Source, ToolSpec};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::{
    DynamicImage, GenericImageView as _, ImageDecoder as _, ImageEncoder as _, Pixel as _,
    codecs::png::PngEncoder,
};
use std::io::Read as _;

/// Turns the masks of a request into the kind that `target` reads. The codec of the target refuses
/// one that has no bytes here.
pub async fn fit(request: &mut Request, target: Protocol) -> Result<(), Refused> {
    let (from, to) = match target {
        Protocol::Gemini => (MediaUse::EditMask, MediaUse::EditMaskWhite),
        Protocol::OpenaiImage | Protocol::Responses => {
            (MediaUse::EditMaskWhite, MediaUse::EditMask)
        }
        _ => return Ok(()),
    };
    let nodes = request.input.nodes.iter_mut();
    let is_mask = |node: &Node| matches!(&node.kind, Kind::Media(media) if media.purpose == from);
    let nodes = nodes.filter(|node| is_mask(node));
    let in_nodes = nodes.filter_map(|node| match &mut node.kind {
        Kind::Media(media) => Some(media),
        _ => None,
    });
    let tools = request.tools.iter_mut();
    let in_tools = tools.filter_map(|tool| match &mut tool.spec {
        ToolSpec::Builtin { mask, .. } => mask.as_mut(),
        _ => None,
    });
    for media in in_nodes.chain(in_tools) {
        if media.purpose == from {
            convert(media, to).await.map_err(Refused)?;
        }
    }
    Ok(())
}

async fn convert(media: &mut Media, to: MediaUse) -> Result<(), String> {
    let Source::Inline { data } = &mut media.source else {
        return Ok(());
    };
    let limits = crate::runtime_settings::current();
    let max = limits.image_transform_max_encoded_bytes;
    let size = payload::text_len(data) / 4 * 3;
    if size > max.saturating_add(2) {
        return Err("Image edit mask exceeds the configured byte limit".into());
    }
    let input = Charge::acquire(size).await?;
    let text = std::mem::take(data);
    let max_pixels = limits.image_transform_max_pixels as u64;
    let work = move || {
        let _input = input;
        invert(&text, max, max_pixels, to == MediaUse::EditMaskWhite)
    };
    *data = payload::spawn_blocking(work)
        .await
        .map_err(|error| error.to_string())??;
    media.media_type = Some("image/png".into());
    media.purpose = to;
    Ok(())
}

/// Draws the same area in the other kind of mask, also where it is only partly covered.
fn invert(data: &str, max_bytes: usize, max_pixels: u64, to_white: bool) -> Result<String, String> {
    let mut bytes = Vec::new();
    bytes::reader(data)
        .and_then(|reader| reader.take(max_bytes as u64 + 1).read_to_end(&mut bytes))
        .map_err(|error| error.to_string())?;
    if bytes.len() > max_bytes {
        return Err("Image edit mask exceeds the configured byte limit".into());
    }
    let decoder = pixels::decoder(&bytes).ok_or("Cannot read image edit mask")?;
    let size = pixels::estimate(decoder.dimensions(), decoder.total_bytes(), max_pixels)
        .ok_or("Image edit mask exceeds the configured decode limit")?;
    let _pixels = Charge::reserve(memory::Kind::Work, size)
        .ok_or("Insufficient memory for image edit mask")?;
    let decoded = DynamicImage::from_decoder(decoder)
        .map_err(|error| format!("Cannot decode image edit mask: {error}"))?;
    if to_white && !decoded.color().has_alpha() {
        return Err("OpenAI image edit masks require an alpha channel".into());
    }
    let (width, height) = decoded.dimensions();
    let mut mask = decoded.into_rgba8();
    for pixel in mask.pixels_mut() {
        *pixel = if to_white {
            let edited = 255 - pixel[3];
            image::Rgba([edited, edited, edited, 255])
        } else {
            image::Rgba([0, 0, 0, 255 - pixel.to_luma()[0]])
        };
    }
    let mut output = Vec::new();
    PngEncoder::new(&mut output)
        .write_image(&mask, width, height, image::ExtendedColorType::Rgba8)
        .map_err(|error| format!("Cannot encode image edit mask: {error}"))?;
    Ok(STANDARD.encode(output))
}
