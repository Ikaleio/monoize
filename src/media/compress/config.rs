use serde::{Deserialize, Deserializer, Serialize, de::Error};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ImageCompressConfig {
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "max_edge_px"
    )]
    pub max_edge_px: Option<u32>,
    pub default_format: OutputFormat,
    pub alpha_format: AlphaFormat,
    #[serde(deserialize_with = "setting::<100, _>")]
    pub jpeg_quality: u8,
    #[serde(deserialize_with = "setting::<99, _>")]
    pub jpegxl_quality: u8,
    #[serde(deserialize_with = "setting::<10, _>")]
    pub jpegxl_effort: u8,
    #[serde(deserialize_with = "setting::<100, _>")]
    pub webp_quality: u8,
    pub skip_if_smaller: bool,
}

impl Default for ImageCompressConfig {
    fn default() -> Self {
        Self {
            max_edge_px: None,
            default_format: OutputFormat::default(),
            alpha_format: AlphaFormat::default(),
            jpeg_quality: 80,
            jpegxl_quality: 90,
            jpegxl_effort: 3,
            webp_quality: 80,
            skip_if_smaller: true,
        }
    }
}

fn max_edge_px<'de, D: Deserializer<'de>>(de: D) -> Result<Option<u32>, D::Error> {
    match Option::<u32>::deserialize(de)? {
        Some(0) => Err(D::Error::custom("max_edge_px must be >= 1")),
        edge => Ok(edge),
    }
}

fn setting<'de, const MAX: u8, D: Deserializer<'de>>(de: D) -> Result<u8, D::Error> {
    let n = u8::deserialize(de)?;
    if (1..=MAX).contains(&n) {
        Ok(n)
    } else {
        Err(D::Error::custom(format!(
            "value must be between 1 and {MAX}"
        )))
    }
}

#[derive(Debug, Default, Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum OutputFormat {
    Original,
    #[default]
    Jpg,
    #[serde(rename = "jpegxl_lossless")]
    JpegxlLossless,
    Jpegxl,
    #[serde(rename = "webp_lossless")]
    WebpLossless,
    Webp,
    Png,
}

impl OutputFormat {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::Jpg => "jpg",
            Self::JpegxlLossless => "jpegxl_lossless",
            Self::Jpegxl => "jpegxl",
            Self::WebpLossless => "webp_lossless",
            Self::Webp => "webp",
            Self::Png => "png",
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AlphaFormat {
    #[default]
    Auto,
    Original,
    Webp,
    #[serde(rename = "webp_lossless")]
    WebpLossless,
    Png,
    Jpegxl,
    #[serde(rename = "jpegxl_lossless")]
    JpegxlLossless,
    Skip,
}

impl AlphaFormat {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Original => "original",
            Self::Webp => "webp",
            Self::WebpLossless => "webp_lossless",
            Self::Png => "png",
            Self::Jpegxl => "jpegxl",
            Self::JpegxlLossless => "jpegxl_lossless",
            Self::Skip => "skip",
        }
    }
}

/// Migrate the single pre-1.23 format without overwriting newer routing choices.
pub fn canonicalize_image_compress_value(raw: &mut Value) -> bool {
    let Some(config) = raw.as_object_mut() else {
        return false;
    };
    let Some(format) = config.remove("output_format") else {
        return false;
    };
    if !config.contains_key("default_format") {
        // Legacy JPEG skipped transparent images; auto would convert them to WebP.
        if format == "jpg" && !config.contains_key("alpha_format") {
            config.insert("alpha_format".into(), "skip".into());
        }
        config.insert("default_format".into(), format);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn legacy_jpeg_preserves_transparency_and_explicit_routes() {
        let mut config = json!({"output_format": "jpg"});
        canonicalize_image_compress_value(&mut config);
        let legacy: ImageCompressConfig = serde_json::from_value(config).unwrap();
        assert_eq!(legacy.alpha_format, AlphaFormat::Skip);

        let mut config = json!({"output_format": "jpg", "default_format": "png"});
        canonicalize_image_compress_value(&mut config);
        let explicit: ImageCompressConfig = serde_json::from_value(config).unwrap();
        assert_eq!(explicit.default_format, OutputFormat::Png);
        assert_eq!(explicit.alpha_format, AlphaFormat::Auto);
    }
}
