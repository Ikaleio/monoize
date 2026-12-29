//! What a price per image goes by. Such a model often reports no tokens at all.

use monoize_core::urp::{ImageGenerationOptions, Kind, Medium, Node, Role};

/// What the request says about images.
#[derive(Debug, Clone, Default)]
pub struct PictureRequest {
    /// Images that go in.
    pub inputs: u64,
    pub quality: Option<String>,
    /// Pixels such as `1024x1024`, or a name such as `2K`.
    pub size: Option<String>,
}

impl PictureRequest {
    pub fn new(inputs: u64, options: Option<&ImageGenerationOptions>) -> Self {
        let options = options.cloned().unwrap_or_default();
        Self {
            inputs,
            quality: options.quality,
            size: options.resolution.or(options.size),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Pictures<'a> {
    pub inputs: u64,
    pub outputs: u64,
    pub quality: Option<&'a str>,
    pub resolution: Option<&'a str>,
}

impl<'a> Pictures<'a> {
    pub fn asked(request: &'a PictureRequest) -> Self {
        // The provider picks an `auto` quality, and its choice counts.
        let is_named = |quality: &&str| !quality.eq_ignore_ascii_case("auto");
        Self {
            inputs: request.inputs,
            outputs: 0,
            quality: request.quality.as_deref().filter(is_named),
            resolution: request.size.as_deref().map(resolution),
        }
    }

    /// A provider bills what came back, so its report wins over the request.
    pub fn made(request: &'a PictureRequest, output: &'a [Node]) -> Self {
        let mut pictures = Self::asked(request);
        for node in output {
            let Kind::Media(media) = &node.kind else {
                continue;
            };
            if node.role != Role::Assistant || media.medium != Medium::Image || media.thought {
                continue;
            }
            pictures.outputs += 1;
            if let Some(facts) = &media.generated {
                pictures.quality = facts.quality.as_deref().or(pictures.quality);
                pictures.resolution = facts
                    .size
                    .as_deref()
                    .map(resolution)
                    .or(pictures.resolution);
            }
        }
        pictures
    }
}

/// The class that price lists put a size in, by its area. A name stays as it is.
fn resolution(size: &str) -> &str {
    let pixels = size.split_once(['x', 'X']).and_then(|(width, height)| {
        Some(width.parse::<u32>().ok()? as u64 * height.parse::<u32>().ok()? as u64)
    });
    match pixels {
        None => size,
        Some(..=1_300_000) => "1k",
        Some(..=3_000_000) => "1.5k",
        Some(..=6_000_000) => "2k",
        Some(_) => "4k",
    }
}
