use super::decode::decode_input_image;
use super::{AlphaFormat, ImageCompressConfig, OutputFormat};
use crate::media::pixels;
use fast_image_resize as fr;
use image::codecs::webp::WebPEncoder;
use image::{DynamicImage, ImageEncoder};
use mozjpeg::{ColorSpace, CompInfoExt, Compress, Decompress};
use oxipng::{BitDepth, ColorType, Deflater, FilterStrategy, Options, RawImage, StripChunks};

pub(super) struct CompressedImageBytes {
    pub(super) media_type: String,
    pub(super) bytes: Vec<u8>,
}

pub(super) enum NormalizedImage {
    Rgb {
        width: u32,
        height: u32,
        pixels: Vec<u8>,
    },
    Rgba {
        width: u32,
        height: u32,
        pixels: Vec<u8>,
    },
}

impl NormalizedImage {
    pub(super) fn from_decoded(image: DynamicImage, has_alpha: bool) -> Self {
        if has_alpha {
            let rgba = image.into_rgba8();
            let (width, height) = rgba.dimensions();
            Self::Rgba {
                width,
                height,
                pixels: rgba.into_raw(),
            }
        } else {
            let rgb = image.into_rgb8();
            let (width, height) = rgb.dimensions();
            Self::Rgb {
                width,
                height,
                pixels: rgb.into_raw(),
            }
        }
    }

    fn dimensions(&self) -> (u32, u32) {
        match self {
            Self::Rgb { width, height, .. } | Self::Rgba { width, height, .. } => (*width, *height),
        }
    }

    fn has_alpha(&self) -> bool {
        matches!(self, Self::Rgba { .. })
    }
}

pub(super) fn compress_image_bytes_with_limit(
    media_type: &str,
    original: Vec<u8>,
    cfg: &ImageCompressConfig,
    max_pixels: u64,
    worker_threads: usize,
) -> Result<Option<CompressedImageBytes>, String> {
    if media_type == "image/jpeg"
        && matches!(
            cfg.default_format,
            OutputFormat::Jpg | OutputFormat::Original
        )
        && let Some(bytes) = recompress_jpeg(&original, cfg, max_pixels)
    {
        return Ok(Some(CompressedImageBytes {
            media_type: "image/jpeg".into(),
            bytes,
        }));
    }
    let Some(decoded) = decode_input_image(&original, max_pixels, worker_threads) else {
        return Ok(None);
    };
    drop(original);

    let Some(target_format) = resolve_target_format(
        cfg.default_format,
        cfg.alpha_format,
        media_type,
        decoded.effective_alpha,
    ) else {
        return Ok(None);
    };

    let resized = resize_if_needed(decoded.normalized, cfg.max_edge_px)?;

    let transformed = match target_format {
        OutputFormat::Original => unreachable!("original output format must be resolved"),
        OutputFormat::Jpg => CompressedImageBytes {
            media_type: "image/jpeg".to_string(),
            bytes: encode_jpeg(&resized, cfg.jpeg_quality)?,
        },
        OutputFormat::JpegxlLossless => CompressedImageBytes {
            media_type: "image/jxl".to_string(),
            bytes: encode_jpegxl(
                &resized,
                true,
                cfg.jpegxl_quality,
                cfg.jpegxl_effort,
                worker_threads,
            )?,
        },
        OutputFormat::Jpegxl => CompressedImageBytes {
            media_type: "image/jxl".to_string(),
            bytes: encode_jpegxl(
                &resized,
                false,
                cfg.jpegxl_quality,
                cfg.jpegxl_effort,
                worker_threads,
            )?,
        },
        OutputFormat::WebpLossless => CompressedImageBytes {
            media_type: "image/webp".to_string(),
            bytes: encode_webp_lossless(&resized)?,
        },
        OutputFormat::Webp => CompressedImageBytes {
            media_type: "image/webp".to_string(),
            bytes: encode_webp_lossy(&resized, cfg.webp_quality)?,
        },
        OutputFormat::Png => CompressedImageBytes {
            media_type: "image/png".to_string(),
            bytes: encode_png_fast(resized)?,
        },
    };
    Ok(Some(transformed))
}

// JPEG 4:2:0 already has the layout the encoder wants. Avoid expanding chroma
// to RGB and downsampling it again. Other layouts and resizing use the usual path.
fn recompress_jpeg(input: &[u8], cfg: &ImageCompressConfig, max_pixels: u64) -> Option<Vec<u8>> {
    std::panic::catch_unwind(|| {
        let decoder = Decompress::new_mem(input).ok()?;
        let (width, height) = decoder.size();
        let dimensions = (u32::try_from(width).ok()?, u32::try_from(height).ok()?);
        if decoder.color_space() != ColorSpace::JCS_YCbCr
            || !decoder
                .components()
                .iter()
                .map(CompInfoExt::sampling)
                .eq([(2, 2), (1, 1), (1, 1)])
            || cfg
                .max_edge_px
                .is_some_and(|edge| width.max(height) > edge as usize)
            || width < 16
            || height < 16
        {
            return None;
        }
        pixels::estimate(dimensions, 0, max_pixels)?;
        let mut raw = decoder.raw().ok()?;
        let rows = height.next_multiple_of(16);
        let [y, cb, cr] = raw.components() else {
            return None;
        };
        let mut luma = Vec::with_capacity(y.row_stride() * rows);
        let mut blue = Vec::with_capacity(cb.row_stride() * (rows / 2));
        let mut red = Vec::with_capacity(cr.row_stride() * (rows / 2));
        raw.read_raw_data(&mut [&mut luma, &mut blue, &mut red]);
        raw.finish().ok()?;

        let mut encoder = Compress::new(ColorSpace::JCS_YCbCr);
        encoder.set_size(width, height);
        encoder.set_fastest_defaults();
        encoder.set_quality(f32::from(cfg.jpeg_quality));
        encoder.set_chroma_sampling_pixel_sizes((2, 2), (2, 2));
        encoder.set_raw_data_in(true);
        let mut output = encoder.start_compress(Vec::new()).ok()?;
        if !output.write_raw_data(&[&luma, &blue, &red]) {
            return None;
        }
        output.finish().ok()
    })
    .ok()
    .flatten()
}

fn resolve_target_format(
    default_format: OutputFormat,
    alpha_format: AlphaFormat,
    media_type: &str,
    effective_alpha: bool,
) -> Option<OutputFormat> {
    let selected = if effective_alpha {
        match alpha_format {
            AlphaFormat::Auto => match default_format {
                OutputFormat::Jpg => OutputFormat::Webp,
                other => other,
            },
            AlphaFormat::Skip => return None,
            AlphaFormat::Original => OutputFormat::Original,
            AlphaFormat::Webp => OutputFormat::Webp,
            AlphaFormat::WebpLossless => OutputFormat::WebpLossless,
            AlphaFormat::Png => OutputFormat::Png,
            AlphaFormat::Jpegxl => OutputFormat::Jpegxl,
            AlphaFormat::JpegxlLossless => OutputFormat::JpegxlLossless,
        }
    } else {
        default_format
    };

    let resolved = match selected {
        OutputFormat::Original => output_format_for_media_type(media_type)?,
        concrete => concrete,
    };
    if resolved == OutputFormat::Jpg && effective_alpha {
        return None;
    }
    Some(resolved)
}

fn output_format_for_media_type(media_type: &str) -> Option<OutputFormat> {
    match media_type {
        "image/jpeg" | "image/jpg" => Some(OutputFormat::Jpg),
        "image/png" => Some(OutputFormat::Png),
        "image/webp" => Some(OutputFormat::Webp),
        "image/jxl" => Some(OutputFormat::Jpegxl),
        _ => None,
    }
}

fn resize_if_needed(
    image: NormalizedImage,
    max_edge_px: Option<u32>,
) -> Result<NormalizedImage, String> {
    let Some(max_edge_px) = max_edge_px else {
        return Ok(image);
    };
    let (src_w, src_h) = image.dimensions();
    let max_edge = src_w.max(src_h);
    if max_edge <= max_edge_px {
        return Ok(image);
    }

    let scale = f64::from(max_edge_px) / f64::from(max_edge);
    let dst_w = ((f64::from(src_w) * scale).round() as u32).max(1);
    let dst_h = ((f64::from(src_h) * scale).round() as u32).max(1);
    let has_alpha = image.has_alpha();
    let pixel_type = if has_alpha {
        fr::PixelType::U8x4
    } else {
        fr::PixelType::U8x3
    };
    let pixels = match image {
        NormalizedImage::Rgb { pixels, .. } | NormalizedImage::Rgba { pixels, .. } => pixels,
    };

    let src = fr::images::Image::from_vec_u8(src_w, src_h, pixels, pixel_type)
        .map_err(|err| format!("prepare resize source: {err}"))?;
    let mut dst = fr::images::Image::new(dst_w, dst_h, pixel_type);
    let mut resizer = fr::Resizer::new();
    let options = fr::ResizeOptions::new()
        .resize_alg(fr::ResizeAlg::Convolution(fr::FilterType::Lanczos3))
        .use_alpha(has_alpha);
    resizer
        .resize(&src, &mut dst, Some(&options))
        .map_err(|err| format!("resize image: {err}"))?;

    let out = dst.into_vec();
    Ok(if has_alpha {
        NormalizedImage::Rgba {
            width: dst_w,
            height: dst_h,
            pixels: out,
        }
    } else {
        NormalizedImage::Rgb {
            width: dst_w,
            height: dst_h,
            pixels: out,
        }
    })
}

fn encode_jpeg(image: &NormalizedImage, quality: u8) -> Result<Vec<u8>, String> {
    let NormalizedImage::Rgb {
        width,
        height,
        pixels,
    } = image
    else {
        return Err("jpeg encoding requires an opaque rgb image".to_string());
    };
    let width = *width;
    let height = *height;
    std::panic::catch_unwind(|| {
        let mut compressor = Compress::new(ColorSpace::JCS_RGB);
        compressor.set_size(width as usize, height as usize);
        compressor.set_fastest_defaults();
        compressor.set_quality(f32::from(quality));
        let mut compressor = compressor
            .start_compress(Vec::new())
            .map_err(|err| format!("start mozjpeg compression: {err}"))?;
        compressor
            .write_scanlines(pixels)
            .map_err(|err| format!("encode jpeg with mozjpeg: {err}"))?;
        compressor
            .finish()
            .map_err(|err| format!("finish mozjpeg compression: {err}"))
    })
    .map_err(|_| "mozjpeg panicked while encoding jpeg".to_string())?
}

fn encode_png_fast(image: NormalizedImage) -> Result<Vec<u8>, String> {
    let (width, height, color_type, pixels) = match image {
        NormalizedImage::Rgb {
            width,
            height,
            pixels,
        } => (
            width,
            height,
            ColorType::RGB {
                transparent_color: None,
            },
            pixels,
        ),
        NormalizedImage::Rgba {
            width,
            height,
            pixels,
        } => (width, height, ColorType::RGBA, pixels),
    };
    let raw = RawImage::new(width, height, color_type, BitDepth::Eight, pixels)
        .map_err(|err| format!("prepare raw png image: {err}"))?;
    // Single Sub row filter + Libdeflater L1 keeps 4K PNG re-encoding within ~25-100ms
    // instead of multi-second multi-filter searches.
    let mut options = Options::from_preset(0);
    options.strip = StripChunks::Safe;
    options.filters = [FilterStrategy::SUB].into_iter().collect();
    options.deflater = Deflater::Libdeflater { compression: 1 };
    raw.create_optimized_png(&options)
        .map_err(|err| format!("encode png with oxipng: {err}"))
}

fn encode_webp_lossless(image: &NormalizedImage) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let encoder = WebPEncoder::new_lossless(&mut out);
    match image {
        NormalizedImage::Rgb {
            width,
            height,
            pixels,
        } => encoder
            .write_image(pixels, *width, *height, image::ExtendedColorType::Rgb8)
            .map_err(|err| format!("encode lossless webp: {err}"))?,
        NormalizedImage::Rgba {
            width,
            height,
            pixels,
        } => encoder
            .write_image(pixels, *width, *height, image::ExtendedColorType::Rgba8)
            .map_err(|err| format!("encode lossless webp: {err}"))?,
    }
    Ok(out)
}

fn encode_webp_lossy(image: &NormalizedImage, quality: u8) -> Result<Vec<u8>, String> {
    let mut config =
        webp::WebPConfig::new().map_err(|_| "initialize libwebp config".to_string())?;
    config.lossless = 0;
    config.quality = f32::from(quality);
    config.method = 0;
    config.thread_level = 1;

    let result = match image {
        NormalizedImage::Rgb {
            width,
            height,
            pixels,
        } => webp::Encoder::from_rgb(pixels, *width, *height).encode_advanced(&config),
        NormalizedImage::Rgba {
            width,
            height,
            pixels,
        } => webp::Encoder::from_rgba(pixels, *width, *height).encode_advanced(&config),
    };
    result
        .map(|encoded| encoded.to_vec())
        .map_err(|err| format!("encode lossy webp: {err:?}"))
}

fn jpegxl_speed_from_effort(effort: u8) -> Result<jpegxl_rs::encode::EncoderSpeed, String> {
    use jpegxl_rs::encode::EncoderSpeed;
    match effort {
        1 => Ok(EncoderSpeed::Lightning),
        2 => Ok(EncoderSpeed::Thunder),
        3 => Ok(EncoderSpeed::Falcon),
        4 => Ok(EncoderSpeed::Cheetah),
        5 => Ok(EncoderSpeed::Hare),
        6 => Ok(EncoderSpeed::Wombat),
        7 => Ok(EncoderSpeed::Squirrel),
        8 => Ok(EncoderSpeed::Kitten),
        9 => Ok(EncoderSpeed::Tortoise),
        10 => Ok(EncoderSpeed::Glacier),
        _ => Err("jpegxl_effort must be between 1 and 10".to_string()),
    }
}

fn encode_jpegxl(
    image: &NormalizedImage,
    lossless: bool,
    quality: u8,
    effort: u8,
    threads: usize,
) -> Result<Vec<u8>, String> {
    let (width, height, pixels, channels, has_alpha) = match image {
        NormalizedImage::Rgb {
            width,
            height,
            pixels,
        } => (*width, *height, pixels.as_slice(), 3, false),
        NormalizedImage::Rgba {
            width,
            height,
            pixels,
        } => (*width, *height, pixels.as_slice(), 4, true),
    };
    let speed = jpegxl_speed_from_effort(effort)?;
    let runner = jpegxl_rs::ThreadsRunner::new(None, Some(threads))
        .ok_or_else(|| "create libjxl parallel runner: out of memory".to_string())?;

    let mut encoder = if lossless {
        jpegxl_rs::encoder_builder()
            .parallel_runner(&runner)
            .has_alpha(has_alpha)
            .lossless(true)
            .uses_original_profile(true)
            .speed(speed)
            .color_encoding(jpegxl_rs::encode::ColorEncoding::Srgb)
            .build()
    } else {
        jpegxl_rs::encoder_builder()
            .parallel_runner(&runner)
            .has_alpha(has_alpha)
            .lossless(false)
            .jpeg_quality(f32::from(quality))
            .speed(speed)
            .color_encoding(jpegxl_rs::encode::ColorEncoding::Srgb)
            .build()
    }
    .map_err(|err| format!("initialize jpeg xl encoder: {err}"))?;

    let frame = jpegxl_rs::encode::EncoderFrame::new(pixels).num_channels(channels);
    encoder
        .encode_frame(&frame, width, height)
        .map_err(|err| format!("encode jpeg xl: {err}"))
}
