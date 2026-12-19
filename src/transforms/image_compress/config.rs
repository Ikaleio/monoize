use crate::transforms::{TransformConfig, TransformError};
use serde::Deserialize;
use serde_json::{Value, json};
use std::any::Any;

#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Config {
    #[serde(default)]
    pub(super) max_edge_px: Option<u32>,
    #[serde(default)]
    pub(super) default_format: OutputFormat,
    #[serde(default)]
    pub(super) alpha_format: AlphaFormat,
    #[serde(default = "default_jpeg_quality")]
    pub(super) jpeg_quality: u8,
    #[serde(default = "default_jpegxl_quality")]
    pub(super) jpegxl_quality: u8,
    #[serde(default = "default_jpegxl_effort")]
    pub(super) jpegxl_effort: u8,
    #[serde(default = "default_webp_quality")]
    pub(super) webp_quality: u8,
    #[serde(default = "default_skip_if_smaller")]
    pub(super) skip_if_smaller: bool,
}

#[derive(Debug, Default, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(super) enum OutputFormat {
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

#[derive(Debug, Default, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(super) enum AlphaFormat {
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

fn default_jpeg_quality() -> u8 {
    80
}

fn default_jpegxl_quality() -> u8 {
    90
}

fn default_jpegxl_effort() -> u8 {
    3
}

fn default_webp_quality() -> u8 {
    80
}

fn default_skip_if_smaller() -> bool {
    true
}

impl TransformConfig for Config {
    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Image-subject wording of the `max_edge_px` description, per TF-8d language.
pub(super) struct CompressionSubject {
    pub(super) en: &'static str,
    pub(super) zh: &'static str,
    pub(super) zh_tw: &'static str,
    pub(super) ja: &'static str,
}

pub(super) const REQUEST_IMAGES: CompressionSubject = CompressionSubject {
    en: "request",
    zh: "请求",
    zh_tw: "請求",
    ja: "リクエスト",
};

pub(super) const ASSISTANT_OUTPUT_IMAGES: CompressionSubject = CompressionSubject {
    en: "assistant-output",
    zh: "助手输出",
    zh_tw: "助理輸出",
    ja: "アシスタント出力",
};

fn format_routing_schema_properties() -> Value {
    json!({
        "default_format": {
            "type": "string",
            "enum": ["jpg", "jpegxl", "jpegxl_lossless", "webp", "webp_lossless", "png", "original"],
            "default": "jpg",
            "description": "Output format for opaque static images, including RGBA images whose pixels are all opaque.",
            "x-localized-description": {
                "en": "Output format for opaque static images, including RGBA images whose pixels are all opaque.",
                "zh": "不透明静图的输出格式（包含所有像素均不透明的 RGBA 图）。",
                "zh-TW": "不透明靜圖的輸出格式（包含所有像素皆不透明的 RGBA 圖）。",
                "ja": "不透明な静止画の出力形式（全ピクセルが不透明な RGBA 画像を含む）。"
            }
        },
        "alpha_format": {
            "type": "string",
            "enum": ["auto", "webp", "webp_lossless", "png", "jpegxl", "jpegxl_lossless", "original", "skip"],
            "default": "auto",
            "description": "Output format when an image has transparent pixels. Auto reuses default_format when it supports alpha, or uses webp when default_format is jpg.",
            "x-localized-description": {
                "en": "Output format when an image has transparent pixels. Auto reuses default_format when it supports alpha, or uses webp when default_format is jpg.",
                "zh": "图片存在透明像素时的输出格式。auto 会在 default_format 支持透明时沿用它，default_format 为 jpg 时回落到 webp。",
                "zh-TW": "圖片存在透明像素時的輸出格式。auto 會在 default_format 支援透明時沿用它，default_format 為 jpg 時回落至 webp。",
                "ja": "透過ピクセルを含む画像の出力形式。auto は default_format が透過対応ならそれを再利用し、jpg の場合は webp を使います。"
            }
        }
    })
}

pub(super) fn image_compression_config_schema(subject: &CompressionSubject) -> Value {
    let max_edge_en = format!(
        "Optional maximum width or height of compressed {} images. Omit to preserve the original dimensions.",
        subject.en
    );
    let mut properties = format_routing_schema_properties()
        .as_object()
        .cloned()
        .unwrap_or_default();
    let extra = json!({
        "max_edge_px": {
            "type": "integer",
            "minimum": 1,
            "description": max_edge_en,
            "x-localized-description": {
                "en": max_edge_en,
                "zh": format!("压缩后{}图像的最大宽度或高度（可选）。不填则保留原始尺寸。", subject.zh),
                "zh-TW": format!("壓縮後{}影像的最大寬度或高度（選填）。不填則保留原始尺寸。", subject.zh_tw),
                "ja": format!("圧縮後の{}画像の最大幅または最大高さ（任意）。省略すると元のサイズを保持します。", subject.ja)
            }
        },
        "jpeg_quality": {
            "type": "integer",
            "minimum": 1,
            "maximum": 100,
            "default": 80,
            "description": "JPEG quality used for JPEG output.",
            "x-localized-description": {
                "en": "JPEG quality used for JPEG output.",
                "zh": "输出 JPEG 时使用的 JPEG 质量。",
                "zh-TW": "輸出 JPEG 時使用的 JPEG 品質。",
                "ja": "JPEG で出力するときの JPEG 品質。"
            }
        },
        "jpegxl_quality": {
            "type": "integer",
            "minimum": 1,
            "maximum": 99,
            "default": 90,
            "description": "Quality used for lossy JPEG XL output. Quality 100 is reserved for the separate lossless mode.",
            "x-localized-description": {
                "en": "Quality used for lossy JPEG XL output. Quality 100 is reserved for the separate lossless mode.",
                "zh": "有损 JPEG XL 输出使用的质量。质量 100 保留给单独的无损模式。",
                "zh-TW": "有損 JPEG XL 輸出使用的品質。品質 100 保留給獨立的無損模式。",
                "ja": "非可逆 JPEG XL 出力の品質。品質 100 は別の可逆モード用に予約されています。"
            }
        },
        "jpegxl_effort": {
            "type": "integer",
            "minimum": 1,
            "maximum": 10,
            "default": 3,
            "description": "JPEG XL encoding effort for both modes. Higher values compress more slowly.",
            "x-localized-description": {
                "en": "JPEG XL encoding effort for both modes. Higher values compress more slowly.",
                "zh": "JPEG XL 编码强度，两种模式通用。数值越高，压缩越慢。",
                "zh-TW": "JPEG XL 編碼強度，兩種模式通用。數值越高，壓縮越慢。",
                "ja": "両モード共通の JPEG XL エンコード強度。値が大きいほど圧縮に時間がかかります。"
            }
        },
        "webp_quality": {
            "type": "integer",
            "minimum": 1,
            "maximum": 100,
            "default": 80,
            "description": "Quality used for lossy WebP output.",
            "x-localized-description": {
                "en": "Quality used for lossy WebP output.",
                "zh": "有损 WebP 输出使用的质量。",
                "zh-TW": "有損 WebP 輸出使用的品質。",
                "ja": "非可逆 WebP 出力の品質。"
            }
        },
        "skip_if_smaller": {
            "type": "boolean",
            "default": true,
            "description": "Keep the original image when compression does not reduce payload size.",
            "x-localized-description": {
                "en": "Keep the original image when compression does not reduce payload size.",
                "zh": "压缩未能减小数据大小时，保留原图。",
                "zh-TW": "壓縮未能減少資料大小時，保留原圖。",
                "ja": "圧縮してもデータサイズが小さくならない場合は元の画像を保持します。"
            }
        }
    });
    if let Some(extra_map) = extra.as_object() {
        properties.extend(extra_map.clone());
    }
    json!({
        "type": "object",
        "properties": properties,
        "additionalProperties": false
    })
}

pub(super) fn parse_image_compression_config(
    raw: Value,
) -> Result<Box<dyn TransformConfig>, TransformError> {
    let cfg: Config =
        serde_json::from_value(raw).map_err(|e| TransformError::InvalidConfig(e.to_string()))?;
    if cfg.max_edge_px == Some(0) {
        return Err(TransformError::InvalidConfig(
            "max_edge_px must be >= 1".to_string(),
        ));
    }
    if !(1..=100).contains(&cfg.jpeg_quality) {
        return Err(TransformError::InvalidConfig(
            "jpeg_quality must be between 1 and 100".to_string(),
        ));
    }
    if !(1..=99).contains(&cfg.jpegxl_quality) {
        return Err(TransformError::InvalidConfig(
            "jpegxl_quality must be between 1 and 99".to_string(),
        ));
    }
    if !(1..=10).contains(&cfg.jpegxl_effort) {
        return Err(TransformError::InvalidConfig(
            "jpegxl_effort must be between 1 and 10".to_string(),
        ));
    }
    if !(1..=100).contains(&cfg.webp_quality) {
        return Err(TransformError::InvalidConfig(
            "webp_quality must be between 1 and 100".to_string(),
        ));
    }
    Ok(Box::new(cfg))
}
