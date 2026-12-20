use super::codec::NormalizedImage;
use crate::urp::media::detect_isobmff_image_mime;
use image::codecs::png::PngDecoder;
use image::codecs::webp::WebPDecoder;
use image::{DynamicImage, ImageDecoder, ImageFormat};
use jpegxl_rs::ThreadsRunner;
use jpegxl_rs::decode::{Event, Events};
use std::io::Cursor;

pub(super) fn is_supported_media_type(media_type: &str) -> bool {
    matches!(
        media_type,
        "image/jpeg"
            | "image/jpg"
            | "image/png"
            | "image/webp"
            | "image/heic"
            | "image/heif"
            | "image/avif"
            | "image/jxl"
            | "image/bmp"
            | "image/tiff"
            | "image/tif"
            | "image/x-icon"
            | "image/vnd.microsoft.icon"
            | "image/qoi"
    )
}

/// Formats accepted natively by every major LLM vision API.
/// Non-universal inputs (HEIC, AVIF, JXL, BMP, TIFF, ICO, QOI) must still
/// transcode when routed to another format even if `skip_if_smaller` is enabled.
pub(super) fn is_universal_media_type(media_type: &str) -> bool {
    matches!(media_type, "image/jpeg" | "image/png" | "image/webp")
}

pub(super) fn detected_media_type(bytes: &[u8]) -> Option<&'static str> {
    if is_jxl_magic(bytes) {
        return Some("image/jxl");
    }
    if let Some(mime) = detect_isobmff_image_mime(bytes) {
        return Some(mime);
    }
    match image::guess_format(bytes).ok()? {
        ImageFormat::Jpeg => Some("image/jpeg"),
        ImageFormat::Png => Some("image/png"),
        ImageFormat::WebP => Some("image/webp"),
        ImageFormat::Gif => Some("image/gif"),
        ImageFormat::Bmp => Some("image/bmp"),
        ImageFormat::Tiff => Some("image/tiff"),
        ImageFormat::Ico => Some("image/x-icon"),
        ImageFormat::Qoi => Some("image/qoi"),
        _ => None,
    }
}

pub(super) fn is_jxl_magic(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xff, 0x0a]) || bytes.starts_with(b"\x00\x00\x00\x0cJXL \r\n\x87\x0a")
}

pub(super) struct DecodedInput {
    pub(super) normalized: NormalizedImage,
    pub(super) effective_alpha: bool,
}

pub(super) fn decode_input_image(
    original: &[u8],
    max_pixels: u64,
    worker_threads: usize,
) -> Option<DecodedInput> {
    if is_jxl_magic(original) {
        return decode_jxl_input(original, worker_threads);
    }
    if detect_isobmff_image_mime(original).is_some() {
        return decode_heif_or_avif_input(original, max_pixels, worker_threads);
    }
    decode_standard_input(original)
}

fn decode_heif_or_avif_input(
    original: &[u8],
    max_pixels: u64,
    worker_threads: usize,
) -> Option<DecodedInput> {
    let options = heifer::Options::new()
        .with_max_pixels(max_pixels)
        .with_max_threads(worker_threads);
    let image = heifer::decode_with_options(original, &options).ok()?;
    if image.has_alpha {
        let rgba = image.to_rgba8();
        let effective_alpha = rgba.as_chunks::<4>().0.iter().any(|px| px[3] != u8::MAX);
        let normalized = if effective_alpha {
            NormalizedImage::Rgba {
                width: image.width,
                height: image.height,
                pixels: rgba,
            }
        } else {
            NormalizedImage::Rgb {
                width: image.width,
                height: image.height,
                pixels: image.to_rgb8(),
            }
        };
        Some(DecodedInput {
            normalized,
            effective_alpha,
        })
    } else {
        Some(DecodedInput {
            normalized: NormalizedImage::Rgb {
                width: image.width,
                height: image.height,
                pixels: image.to_rgb8(),
            },
            effective_alpha: false,
        })
    }
}

fn jxl_dimensions(original: &[u8]) -> Option<(u32, u32)> {
    let runner = ThreadsRunner::new(None, Some(1))?;
    let mut probe_decoder = jpegxl_rs::decoder_builder()
        .parallel_runner(&runner)
        .build()
        .ok()?;
    let mut session = probe_decoder.session(Events::BASIC_INFO).ok()?;
    let mut slice = original;
    let info = loop {
        match session.process(&mut slice).ok()? {
            Event::BasicInfo(info) => break info,
            Event::NeedMoreInput => return None,
            _ => {}
        }
    };
    if info.have_animation == true.into() {
        return None;
    }
    Some((info.xsize, info.ysize))
}

pub(super) fn working_bytes(original: &[u8], max_pixels: u64) -> Option<usize> {
    let (width, height) = if is_jxl_magic(original) {
        jxl_dimensions(original)?
    } else if detect_isobmff_image_mime(original).is_some() {
        let info = heifer::read_info(original).ok()?;
        if !info.has_primary_image || info.has_sequence {
            return None;
        }
        (info.width, info.height)
    } else {
        let decoder = crate::media::pixels::decoder(original)?;
        return crate::media::pixels::estimate(
            decoder.dimensions(),
            decoder.total_bytes(),
            max_pixels,
        );
    };
    let output = u64::from(width)
        .checked_mul(u64::from(height))?
        .checked_mul(4)?;
    crate::media::pixels::estimate((width, height), output, max_pixels)
}

fn decode_jxl_input(original: &[u8], worker_threads: usize) -> Option<DecodedInput> {
    let runner = ThreadsRunner::new(None, Some(worker_threads))?;
    let decoder = jpegxl_rs::decoder_builder()
        .parallel_runner(&runner)
        .build()
        .ok()?;
    let (meta, pixels) = decoder.decode_with::<u8>(original).ok()?;
    let width = meta.width;
    let height = meta.height;
    let pixel_count = usize::try_from(u64::from(width).checked_mul(u64::from(height))?).ok()?;
    if pixel_count == 0 || !pixels.len().is_multiple_of(pixel_count) {
        return None;
    }
    let channels = pixels.len() / pixel_count;
    let decoded = match channels {
        1 => DynamicImage::ImageLuma8(image::GrayImage::from_raw(width, height, pixels)?),
        2 => DynamicImage::ImageLumaA8(image::GrayAlphaImage::from_raw(width, height, pixels)?),
        3 => DynamicImage::ImageRgb8(image::RgbImage::from_raw(width, height, pixels)?),
        4 => DynamicImage::ImageRgba8(image::RgbaImage::from_raw(width, height, pixels)?),
        _ => return None,
    };
    let effective_alpha = has_effective_alpha(&decoded);
    Some(DecodedInput {
        normalized: NormalizedImage::from_decoded(decoded, effective_alpha),
        effective_alpha,
    })
}

fn decode_standard_input(original: &[u8]) -> Option<DecodedInput> {
    if is_animated_standard_image(image::guess_format(original).ok(), original) {
        return None;
    }
    let decoded = DynamicImage::from_decoder(crate::media::pixels::decoder(original)?).ok()?;
    let effective_alpha = has_effective_alpha(&decoded);
    Some(DecodedInput {
        normalized: NormalizedImage::from_decoded(decoded, effective_alpha),
        effective_alpha,
    })
}

fn is_animated_standard_image(format: Option<ImageFormat>, bytes: &[u8]) -> bool {
    match format {
        Some(ImageFormat::Gif) => true,
        Some(ImageFormat::Png) => PngDecoder::new(Cursor::new(bytes))
            .ok()
            .and_then(|decoder| decoder.is_apng().ok())
            .unwrap_or(false),
        Some(ImageFormat::WebP) => WebPDecoder::new(Cursor::new(bytes))
            .map(|decoder| decoder.has_animation())
            .unwrap_or(false),
        _ => false,
    }
}

fn has_effective_alpha(image: &DynamicImage) -> bool {
    if !image.color().has_alpha() {
        return false;
    }
    match image {
        DynamicImage::ImageRgba8(buf) => buf
            .as_raw()
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[3] != u8::MAX),
        DynamicImage::ImageRgba16(buf) => buf
            .as_raw()
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[3] != u16::MAX),
        DynamicImage::ImageRgba32F(buf) => {
            buf.as_raw().as_chunks::<4>().0.iter().any(|px| px[3] < 1.0)
        }
        DynamicImage::ImageLumaA8(buf) => buf
            .as_raw()
            .as_chunks::<2>()
            .0
            .iter()
            .any(|px| px[1] != u8::MAX),
        DynamicImage::ImageLumaA16(buf) => buf
            .as_raw()
            .as_chunks::<2>()
            .0
            .iter()
            .any(|px| px[1] != u16::MAX),
        _ => image
            .to_rgba8()
            .as_raw()
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[3] != u8::MAX),
    }
}
