use crate::urp::media::{MediaError, base64_reader};
use crate::urp::{ImageSource, MediaMetadata, ProviderProtocol};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{GenericImageView, ImageEncoder, ImageReader, Pixel, codecs::png::PngEncoder};
use std::io::{Cursor, Read};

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
    let mut bytes = Vec::new();
    base64_reader(data)?
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    let reader = ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let decoded = reader
        .decode()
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
