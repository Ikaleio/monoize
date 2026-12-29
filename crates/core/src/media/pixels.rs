use image::{ImageDecoder, ImageReader, Limits};
use std::io::Cursor;

pub(crate) fn decoder(input: &[u8]) -> Option<impl ImageDecoder + '_> {
    let settings = crate::runtime_settings::current();
    let mut reader = ImageReader::new(Cursor::new(input))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(settings.image_transform_max_decoded_bytes as u64);
    let side = u32::try_from(settings.image_transform_max_pixels).ok()?;
    limits.max_image_width = Some(side);
    limits.max_image_height = Some(side);
    reader.limits(limits);
    reader.into_decoder().ok()
}

// Some image decoders treat max_alloc as a hint. Check the actual output
// layout too, including high-bit-depth input and conversion to RGB(A)8.
pub(crate) fn estimate(
    (width, height): (u32, u32),
    decoded: u64,
    max_pixels: u64,
) -> Option<usize> {
    let pixels = u64::from(width).checked_mul(u64::from(height))?;
    let max_bytes = crate::runtime_settings::current().image_transform_max_decoded_bytes as u64;
    if pixels == 0 || pixels > max_pixels || decoded > max_bytes {
        return None;
    }
    let rgba = pixels.checked_mul(4)?;
    if rgba > max_bytes {
        return None;
    }
    usize::try_from(decoded.max(rgba).checked_add(rgba)?).ok()
}
