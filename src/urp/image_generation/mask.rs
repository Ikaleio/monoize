use crate::resources::memory::{Charge, Kind};
use crate::urp::media::{MediaError, base64_reader};
use crate::urp::{ImageSource, MediaMetadata, ProviderProtocol};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{
    DynamicImage, GenericImageView, ImageDecoder, ImageEncoder, Pixel, codecs::png::PngEncoder,
};
use std::io::Read;

/// Gemini edits white pixels. OpenAI edits transparent pixels. Convert the selection,
/// including intermediate coverage, only when the target uses the other convention.
pub(crate) fn prepare(
    source: &mut ImageSource,
    metadata: &mut MediaMetadata,
    target: ProviderProtocol,
) -> Result<(), MediaError> {
    let white = match target {
        ProviderProtocol::Gemini => true,
        ProviderProtocol::OpenaiImage | ProviderProtocol::Responses => false,
        _ => {
            return Err(MediaError::capability(
                "This upstream cannot represent an image edit mask",
            ));
        }
    };
    if white == metadata.white_edit_mask {
        return Ok(());
    }
    let ImageSource::Base64 { data, media_type } = source else {
        return Err(MediaError::capability(
            "Mask conversion requires inline image bytes",
        ));
    };
    let limits = crate::runtime_settings::current();
    let max = limits.image_transform_max_encoded_bytes;
    let len = crate::payload::text_len(data) / 4 * 3;
    if len > max.saturating_add(2) {
        return Err("Image edit mask exceeds the configured byte limit".into());
    }
    let _input =
        Charge::reserve(Kind::Work, len).ok_or("Insufficient memory for image edit mask")?;
    let mut bytes = Vec::with_capacity(len);
    base64_reader(data)?
        .take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > max {
        return Err("Image edit mask exceeds the configured byte limit".into());
    }
    let decoder = crate::media::pixels::decoder(&bytes).ok_or("Cannot read image edit mask")?;
    let work = crate::media::pixels::estimate(
        decoder.dimensions(),
        decoder.total_bytes(),
        limits.image_transform_max_pixels as u64,
    )
    .ok_or("Image edit mask exceeds the configured decode limit")?;
    let _pixels =
        Charge::reserve(Kind::Work, work).ok_or("Insufficient memory for image edit mask")?;
    let decoded = DynamicImage::from_decoder(decoder)
        .map_err(|e| format!("Cannot decode image edit mask: {e}"))?;
    if white && !decoded.color().has_alpha() {
        return Err("OpenAI image edit masks require an alpha channel".into());
    }
    let (width, height) = decoded.dimensions();
    let mut output = Vec::new();
    let encoder = PngEncoder::new(&mut output);
    let mut mask = decoded.into_rgba8();
    if white {
        for p in mask.pixels_mut() {
            let edit = 255 - p[3];
            *p = image::Rgba([edit, edit, edit, 255]);
        }
    } else {
        for p in mask.pixels_mut() {
            let alpha = 255 - p.to_luma()[0];
            *p = image::Rgba([0, 0, 0, alpha]);
        }
    }
    encoder
        .write_image(&mask, width, height, image::ExtendedColorType::Rgba8)
        .map_err(|e| format!("Cannot encode image edit mask: {e}"))?;
    *data = STANDARD.encode(output);
    *media_type = "image/png".into();
    metadata.white_edit_mask = white;
    Ok(())
}
