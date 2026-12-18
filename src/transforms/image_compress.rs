use crate::image_transform_cache::CachedImagePayload;
use crate::transforms::{
    ApplyContext, Phase, Transform, TransformConfig, TransformEntry, TransformError,
    TransformRuntimeContext, TransformState, UrpData,
};
use crate::urp::{
    ImageSource, Node, NodeDelta, NodeHeader, OrdinaryRole, ToolCallType, ToolResultContent,
    UrpStreamEvent,
};
use async_trait::async_trait;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::codecs::png::{CompressionType, FilterType as PngFilterType, PngEncoder};
use image::codecs::webp::WebPEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView, ImageEncoder};
use mozjpeg::{ColorSpace, Compress};
use oxipng::Options;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::any::Any;
use std::collections::HashMap;
use std::io::Cursor;

const TRANSFORM_VERSION: &str = "compress_user_message_images:v7";

#[derive(Debug, Deserialize, Clone)]
struct Config {
    #[serde(default)]
    max_edge_px: Option<u32>,
    #[serde(default = "default_jpeg_quality")]
    jpeg_quality: u8,
    #[serde(default = "default_jpegxl_quality")]
    jpegxl_quality: u8,
    #[serde(default = "default_jpegxl_effort")]
    jpegxl_effort: u8,
    #[serde(default = "default_webp_quality")]
    webp_quality: u8,
    #[serde(default = "default_skip_if_smaller")]
    skip_if_smaller: bool,
    #[serde(default)]
    output_format: OutputFormat,
}

#[derive(Debug, Default, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum OutputFormat {
    #[default]
    Original,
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
    fn as_str(self) -> &'static str {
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

fn default_jpeg_quality() -> u8 {
    80
}

fn default_jpegxl_quality() -> u8 {
    90
}

fn default_jpegxl_effort() -> u8 {
    7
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

pub struct ImageCompressInputTransform;

#[derive(Default)]
struct AssistantStreamState {
    node_kinds: HashMap<u32, StreamImageKind>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StreamImageKind {
    AssistantImage,
    FunctionToolCall,
    Other,
}

impl TransformState for AssistantStreamState {
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

pub struct ImageCompressOutputTransform;

#[async_trait]
impl Transform for ImageCompressInputTransform {
    fn type_id(&self) -> &'static str {
        "image_compress_input"
    }

    fn display_name(&self) -> crate::transforms::LocalizedText {
        &[
            ("en", "Image: compress request images"),
            ("zh", "图像：压缩请求图片"),
        ]
    }

    fn display_description(&self) -> crate::transforms::LocalizedText {
        &[
            (
                "en",
                "Re-encodes and optionally resizes request images, including tool results and function-tool image arguments.",
            ),
            (
                "zh",
                "对请求图片重新编码并可选缩放，包括工具结果和函数工具参数中的图片。",
            ),
        ]
    }

    fn supported_phases(&self) -> &'static [Phase] {
        &[Phase::Request]
    }

    fn config_schema(&self) -> Value {
        image_compression_config_schema(&REQUEST_IMAGES)
    }

    fn parse_config(&self, raw: Value) -> Result<Box<dyn TransformConfig>, TransformError> {
        parse_image_compression_config(raw)
    }

    async fn apply(&self, data: UrpData<'_>, ctx: ApplyContext<'_>) -> Result<(), TransformError> {
        let cfg = ctx.config::<Config>()?.clone();
        let UrpData::Request(req) = data else {
            return Ok(());
        };

        compress_image_nodes(&mut req.input, OrdinaryRole::User, ctx.runtime, &cfg).await?;

        Ok(())
    }
}

#[async_trait]
impl Transform for ImageCompressOutputTransform {
    fn type_id(&self) -> &'static str {
        "image_compress_output"
    }

    fn display_name(&self) -> crate::transforms::LocalizedText {
        &[
            ("en", "Image: compress response images"),
            ("zh", "图像：压缩响应图片"),
        ]
    }

    fn display_description(&self) -> crate::transforms::LocalizedText {
        &[
            (
                "en",
                "Re-encodes and optionally resizes response images, including tool results and function-tool image arguments.",
            ),
            (
                "zh",
                "对响应图片重新编码并可选缩放，包括工具结果和函数工具参数中的图片。",
            ),
        ]
    }

    fn supported_phases(&self) -> &'static [Phase] {
        &[Phase::Response]
    }

    fn config_schema(&self) -> Value {
        image_compression_config_schema(&ASSISTANT_OUTPUT_IMAGES)
    }

    fn parse_config(&self, raw: Value) -> Result<Box<dyn TransformConfig>, TransformError> {
        parse_image_compression_config(raw)
    }

    fn init_state(&self) -> Box<dyn TransformState> {
        Box::new(AssistantStreamState::default())
    }

    async fn apply(
        &self,
        data: UrpData<'_>,
        mut ctx: ApplyContext<'_>,
    ) -> Result<(), TransformError> {
        let cfg = ctx.config::<Config>()?.clone();

        match data {
            UrpData::Response(resp) => {
                compress_image_nodes(&mut resp.output, OrdinaryRole::Assistant, ctx.runtime, &cfg)
                    .await?;
            }
            UrpData::Stream(event) => {
                let runtime = ctx.runtime;
                let stream_state = ctx.state::<AssistantStreamState>()?;
                compress_stream_event(event, stream_state, runtime, &cfg).await?;
            }
            UrpData::Request(_) => {}
        }

        Ok(())
    }
}

/// Image-subject wording of the `max_edge_px` description, per TF-8d language.
struct CompressionSubject {
    en: &'static str,
    zh: &'static str,
    zh_tw: &'static str,
    ja: &'static str,
}

const REQUEST_IMAGES: CompressionSubject = CompressionSubject {
    en: "request",
    zh: "请求",
    zh_tw: "請求",
    ja: "リクエスト",
};

const ASSISTANT_OUTPUT_IMAGES: CompressionSubject = CompressionSubject {
    en: "assistant-output",
    zh: "助手输出",
    zh_tw: "助理輸出",
    ja: "アシスタント出力",
};

fn image_compression_config_schema(subject: &CompressionSubject) -> Value {
    let max_edge_en = format!(
        "Optional maximum width or height of compressed {} images. Omit to preserve the original dimensions.",
        subject.en
    );
    json!({
        "type": "object",
        "properties": {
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
                "default": 7,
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
            },
            "output_format": {
                "type": "string",
                "enum": ["original", "jpg", "jpegxl_lossless", "jpegxl", "webp_lossless", "webp", "png"],
                "default": "original",
                "description": "Output image format. Original preserves the source format.",
                "x-localized-description": {
                    "en": "Output image format. Original preserves the source format.",
                    "zh": "输出图像格式。original 保留源格式。",
                    "zh-TW": "輸出影像格式。original 保留來源格式。",
                    "ja": "出力画像形式。original は元の形式を保持します。"
                }
            }
        },
        "additionalProperties": false
    })
}

fn parse_image_compression_config(raw: Value) -> Result<Box<dyn TransformConfig>, TransformError> {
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

fn split_image_data_url(url: &str) -> Option<(&str, &str)> {
    let payload = url.strip_prefix("data:")?;
    let (meta, data) = payload.split_once(',')?;
    if !meta.ends_with(";base64") {
        return None;
    }
    let media_type = meta.trim_end_matches(";base64");
    if !media_type.starts_with("image/") || data.is_empty() {
        return None;
    }
    Some((media_type, data))
}

async fn compress_image_nodes(
    nodes: &mut [Node],
    role: OrdinaryRole,
    context: &TransformRuntimeContext,
    cfg: &Config,
) -> Result<(), TransformError> {
    if role == OrdinaryRole::User && nodes.iter().any(has_request_image_mask) {
        return Ok(());
    }
    for node in nodes {
        compress_image_node(node, role, context, cfg).await?;
    }
    Ok(())
}

async fn compress_image_node(
    node: &mut Node,
    role: OrdinaryRole,
    context: &TransformRuntimeContext,
    cfg: &Config,
) -> Result<(), TransformError> {
    match node {
        Node::Image {
            role: node_role,
            source,
            ..
        } if *node_role == role => {
            if let Some(next_source) = compress_image_source(context, cfg, source).await? {
                *source = next_source;
            }
        }
        Node::ToolResult { content, .. } => {
            for item in content {
                if let ToolResultContent::Image {
                    source, metadata, ..
                } = item
                    && !metadata.image_mask
                    && !metadata.image_markup
                    && let Some(next_source) = compress_image_source(context, cfg, source).await?
                {
                    *source = next_source;
                }
            }
        }
        Node::ToolCall {
            tool_type: ToolCallType::Function,
            arguments,
            ..
        } => {
            compress_tool_call_arguments(context, cfg, arguments).await?;
        }
        _ => {}
    }
    Ok(())
}

fn has_request_image_mask(node: &Node) -> bool {
    match node {
        Node::Image {
            role: OrdinaryRole::User,
            metadata,
            ..
        } => metadata.image_mask || metadata.image_markup,
        Node::ToolResult { content, .. } => content.iter().any(
            |item| matches!(item, ToolResultContent::Image { metadata, .. } if metadata.image_mask || metadata.image_markup),
        ),
        _ => false,
    }
}

async fn compress_image_source(
    context: &TransformRuntimeContext,
    cfg: &Config,
    source: &ImageSource,
) -> Result<Option<ImageSource>, TransformError> {
    match source {
        ImageSource::Base64 { media_type, data } => {
            compress_base64_image(context, cfg, media_type, data).await
        }
        ImageSource::Url { url, detail } => {
            let Some((media_type, data)) = split_image_data_url(url.as_str()) else {
                return Ok(None);
            };
            let Some(next_source) = compress_base64_image(context, cfg, media_type, data).await?
            else {
                return Ok(None);
            };
            Ok(Some(preserve_url_detail(next_source, detail.clone())))
        }
        ImageSource::FileId { .. } => Ok(None),
    }
}

async fn compress_tool_call_arguments(
    context: &TransformRuntimeContext,
    cfg: &Config,
    arguments: &mut String,
) -> Result<(), TransformError> {
    if !arguments.contains("data:image/")
        && !arguments.contains("base64")
        && !crate::payload::has_large_text(arguments)
    {
        return Ok(());
    }
    let Ok(mut value) = crate::urp::tool_call_json::parse_tool_call_json(arguments) else {
        return Ok(());
    };
    let mut changed = false;
    let mut pending = vec![&mut value];
    while let Some(item) = pending.pop() {
        match item {
            Value::String(url) if url.starts_with("data:image/") => {
                let source = ImageSource::Url {
                    url: url.clone(),
                    detail: None,
                };
                if let Some(ImageSource::Url { url: next, .. }) =
                    compress_image_source(context, cfg, &source).await?
                {
                    *url = next;
                    changed = true;
                }
            }
            Value::Array(items) => pending.extend(items.iter_mut()),
            Value::Object(object) => {
                if matches!(
                    object.get("type").and_then(Value::as_str),
                    Some("image" | "input_image" | "output_image" | "image_url")
                ) && let Some(source) = object.get_mut("source").and_then(Value::as_object_mut)
                    && source.get("type").and_then(Value::as_str) == Some("base64")
                    && let (Some(media_type), Some(data)) = (
                        source.get("media_type").and_then(Value::as_str),
                        source.get("data").and_then(Value::as_str),
                    )
                    && let Some(ImageSource::Base64 { media_type, data }) =
                        compress_base64_image(context, cfg, media_type, data).await?
                {
                    source.insert("media_type".into(), Value::String(media_type));
                    source.insert("data".into(), Value::String(data));
                    changed = true;
                }
                pending.extend(object.values_mut());
            }
            _ => {}
        }
    }
    if changed {
        *arguments =
            crate::urp::tool_call_json::serialize_tool_call_json(&value).map_err(|error| {
                TransformError::Apply(format!("serialize image tool arguments: {error}"))
            })?;
    }
    Ok(())
}

async fn compress_stream_event(
    event: &mut UrpStreamEvent,
    stream_state: &mut AssistantStreamState,
    context: &TransformRuntimeContext,
    cfg: &Config,
) -> Result<(), TransformError> {
    match event {
        UrpStreamEvent::NodeStart {
            node_index, header, ..
        } => {
            let kind = match header {
                NodeHeader::Image {
                    role: OrdinaryRole::Assistant,
                    ..
                } => StreamImageKind::AssistantImage,
                NodeHeader::ToolCall {
                    tool_type: ToolCallType::Function,
                    ..
                } => StreamImageKind::FunctionToolCall,
                _ => StreamImageKind::Other,
            };
            stream_state.node_kinds.insert(*node_index, kind);
        }
        UrpStreamEvent::NodeDelta {
            node_index, delta, ..
        } => match (stream_state.node_kinds.get(&*node_index), delta) {
            (Some(StreamImageKind::AssistantImage), NodeDelta::Image { source }) => {
                if let Some(next_source) = compress_image_source(context, cfg, source).await? {
                    *source = next_source;
                }
            }
            (
                Some(StreamImageKind::FunctionToolCall),
                NodeDelta::ToolCallArguments { arguments },
            ) => {
                compress_tool_call_arguments(context, cfg, arguments).await?;
            }
            _ => {}
        },
        UrpStreamEvent::NodeDone {
            node_index, node, ..
        } => {
            compress_image_node(node, OrdinaryRole::Assistant, context, cfg).await?;
            stream_state.node_kinds.remove(&*node_index);
        }
        UrpStreamEvent::ResponseDone { output, .. } => {
            for entry in output {
                compress_image_node(&mut entry.node, OrdinaryRole::Assistant, context, cfg).await?;
            }
            stream_state.node_kinds.clear();
        }
        _ => {}
    }
    Ok(())
}

fn preserve_url_detail(source: ImageSource, detail: Option<String>) -> ImageSource {
    match source {
        ImageSource::Base64 { media_type, data } => ImageSource::Url {
            url: format!("data:{media_type};base64,{data}"),
            detail,
        },
        ImageSource::Url {
            url,
            detail: next_detail,
        } => ImageSource::Url {
            url,
            detail: next_detail.or(detail),
        },
        source @ ImageSource::FileId { .. } => source,
    }
}

async fn decode_base64_image(
    base64_data: &str,
    max_encoded_bytes: usize,
) -> Result<Option<Vec<u8>>, TransformError> {
    if crate::payload::has_large_text(base64_data) {
        use futures_util::StreamExt as _;
        let mut stream = std::pin::pin!(crate::payload::base64_stream(base64_data.to_owned()));
        let mut bytes = Vec::new();
        while let Some(chunk) = stream.next().await {
            let Ok(chunk) = chunk else {
                return Ok(None);
            };
            if bytes.len().saturating_add(chunk.len()) > max_encoded_bytes {
                return Ok(None);
            }
            bytes.extend_from_slice(&chunk);
        }
        return Ok(Some(bytes));
    }
    let owned = base64_data.to_owned();
    let decoded = tokio::task::spawn_blocking(move || STANDARD.decode(&owned))
        .await
        .map_err(|err| TransformError::Apply(format!("image decode task join failed: {err}")))?;
    Ok(decoded
        .ok()
        .filter(|bytes| bytes.len() <= max_encoded_bytes))
}

async fn compress_base64_image(
    context: &TransformRuntimeContext,
    cfg: &Config,
    media_type: &str,
    base64_data: &str,
) -> Result<Option<ImageSource>, TransformError> {
    if !is_supported_media_type(media_type) {
        return Ok(None);
    }
    let limits = context.image_transform_cache.limits();
    let max_b64 = limits
        .max_encoded_bytes
        .saturating_add(2)
        .saturating_div(3)
        .saturating_mul(4);
    if crate::payload::text_len(base64_data) > max_b64 {
        return Ok(None);
    }
    // Acquire concurrency permit BEFORE decoding Base64 into RAM so queued
    // requests never pin hundreds of MiB of decoded image buffers concurrently.
    let _permit = context
        .image_transform_cache
        .acquire_transform_permit()
        .await
        .map_err(TransformError::Apply)?;
    let Some(original) = decode_base64_image(base64_data, limits.max_encoded_bytes).await? else {
        return Ok(None);
    };
    let original_len = original.len();
    let media_type_owned = media_type.to_owned();
    let cfg_for_key = cfg.clone();
    let (original, source_media_type, cache_key) = tokio::task::spawn_blocking(move || {
        let source_media_type = detected_media_type(&original)
            .map(str::to_owned)
            .unwrap_or(media_type_owned);
        let cache_key = build_cache_key(&source_media_type, &cfg_for_key, &original);
        (original, source_media_type, cache_key)
    })
    .await
    .map_err(|err| TransformError::Apply(format!("image key task join failed: {err}")))?;

    if let Some(hit) = context
        .image_transform_cache
        .read_if_fresh(&cache_key)
        .await
        .map_err(TransformError::Apply)?
    {
        drop(original);
        return Ok(compressed_image_source_async(hit.media_type, hit.data_base64).await);
    }

    let media_type_for_task = source_media_type.clone();
    let cfg_for_task = cfg.clone();
    let max_pixels = limits.max_pixels;
    let skip_if_smaller = cfg.skip_if_smaller;
    let transformed = tokio::task::spawn_blocking(move || {
        let Some(transformed) = compress_image_bytes_with_limit(
            &media_type_for_task,
            original,
            &cfg_for_task,
            max_pixels,
        )?
        else {
            return Ok(None);
        };
        if skip_if_smaller && transformed.bytes.len() >= original_len {
            return Ok(Some((transformed.media_type, None)));
        }
        let encoded = STANDARD.encode(&transformed.bytes);
        Ok::<Option<(String, Option<String>)>, TransformError>(Some((
            transformed.media_type,
            Some(encoded),
        )))
    })
    .await
    .map_err(|err| TransformError::Apply(format!("image compression task join failed: {err}")))??;

    let Some((out_media_type, encoded_base64)) = transformed else {
        return Ok(None);
    };
    let Some(data_base64) = encoded_base64 else {
        if source_media_type == media_type {
            return Ok(None);
        }
        return Ok(compressed_image_source_async(source_media_type, base64_data.to_owned()).await);
    };
    let payload = CachedImagePayload {
        media_type: out_media_type,
        data_base64,
    };
    if let Err(err) = context
        .image_transform_cache
        .write(&cache_key, &payload)
        .await
    {
        tracing::warn!("persist image transform cache entry failed: {err}");
    }
    Ok(compressed_image_source_async(payload.media_type, payload.data_base64).await)
}

async fn compressed_image_source_async(
    media_type: String,
    mut data: String,
) -> Option<ImageSource> {
    if data.len() > crate::payload::CHUNK
        && let Some(payload) = crate::payload::current()
    {
        let res = tokio::task::spawn_blocking(move || -> std::io::Result<String> {
            use std::io::Write as _;
            let mut out = crate::payload::SpoolWriter::new()?;
            out.write_all(data.as_bytes())?;
            Ok(payload.insert(out.finish()?))
        })
        .await;
        match res {
            Ok(Ok(marker)) => data = marker,
            Ok(Err(error)) => {
                tracing::warn!(%error, "retain original image after payload spool write failed");
                return None;
            }
            Err(error) => {
                tracing::warn!(%error, "retain original image after payload spool join failed");
                return None;
            }
        }
    }
    Some(ImageSource::Base64 { media_type, data })
}

fn is_supported_media_type(media_type: &str) -> bool {
    matches!(
        media_type,
        "image/jpeg" | "image/jpg" | "image/png" | "image/webp"
    )
}

fn detected_media_type(bytes: &[u8]) -> Option<&'static str> {
    match image::guess_format(bytes).ok()? {
        image::ImageFormat::Jpeg => Some("image/jpeg"),
        image::ImageFormat::Png => Some("image/png"),
        image::ImageFormat::WebP => Some("image/webp"),
        _ => None,
    }
}

fn build_cache_key(media_type: &str, cfg: &Config, original: &[u8]) -> String {
    let mut digest = Sha256::new();
    digest.update(TRANSFORM_VERSION.as_bytes());
    digest.update([0]);
    digest.update(media_type.as_bytes());
    digest.update([0]);
    digest.update(cfg.max_edge_px.unwrap_or_default().to_le_bytes());
    digest.update([cfg.jpeg_quality]);
    digest.update([cfg.jpegxl_quality]);
    digest.update([cfg.jpegxl_effort]);
    digest.update([cfg.webp_quality]);
    digest.update([u8::from(cfg.skip_if_smaller)]);
    digest.update(cfg.output_format.as_str().as_bytes());
    digest.update([0]);
    digest.update(original);
    digest_hex(&digest.finalize())
}

struct CompressedImageBytes {
    media_type: String,
    bytes: Vec<u8>,
}

fn compress_image_bytes_with_limit(
    media_type: &str,
    original: Vec<u8>,
    cfg: &Config,
    max_pixels: u64,
) -> Result<Option<CompressedImageBytes>, TransformError> {
    let reader = match image::ImageReader::new(Cursor::new(&original)).with_guessed_format() {
        Ok(reader) => reader,
        Err(_) => return Ok(None),
    };
    let dimensions = match reader.into_dimensions() {
        Ok(dimensions) => dimensions,
        Err(_) => return Ok(None),
    };
    if u64::from(dimensions.0) * u64::from(dimensions.1) > max_pixels {
        return Ok(None);
    }
    let decoded = match image::load_from_memory(&original) {
        Ok(image) => image,
        Err(_) => return Ok(None),
    };
    drop(original);
    let output_format = match cfg.output_format {
        OutputFormat::Original => output_format_for_media_type(media_type),
        selected => Some(selected),
    };
    let Some(output_format) = output_format else {
        return Ok(None);
    };
    if output_format == OutputFormat::Jpg && decoded.color().has_alpha() {
        return Ok(None);
    }
    let resized = resize_if_needed(decoded, cfg.max_edge_px);

    let transformed = match output_format {
        OutputFormat::Original => unreachable!("original output format must be resolved"),
        OutputFormat::Jpg => CompressedImageBytes {
            media_type: "image/jpeg".to_string(),
            bytes: encode_image_as_jpeg(resized, cfg.jpeg_quality)?,
        },
        OutputFormat::JpegxlLossless => CompressedImageBytes {
            media_type: "image/jxl".to_string(),
            bytes: encode_image_as_jpegxl(&resized, true, cfg.jpegxl_quality, cfg.jpegxl_effort)?,
        },
        OutputFormat::Jpegxl => CompressedImageBytes {
            media_type: "image/jxl".to_string(),
            bytes: encode_image_as_jpegxl(&resized, false, cfg.jpegxl_quality, cfg.jpegxl_effort)?,
        },
        OutputFormat::WebpLossless => CompressedImageBytes {
            media_type: "image/webp".to_string(),
            bytes: encode_image_as_webp_lossless(&resized)?,
        },
        OutputFormat::Webp => CompressedImageBytes {
            media_type: "image/webp".to_string(),
            bytes: encode_image_as_webp_lossy(&resized, cfg.webp_quality)?,
        },
        OutputFormat::Png => CompressedImageBytes {
            media_type: "image/png".to_string(),
            bytes: encode_image_as_png(&resized)?,
        },
    };
    Ok(Some(transformed))
}

fn digest_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(char::from(HEX[usize::from(byte >> 4)]));
        output.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    output
}

fn output_format_for_media_type(media_type: &str) -> Option<OutputFormat> {
    match media_type {
        "image/jpeg" | "image/jpg" => Some(OutputFormat::Jpg),
        "image/png" => Some(OutputFormat::Png),
        "image/webp" => Some(OutputFormat::WebpLossless),
        _ => None,
    }
}

fn encode_image_as_jpeg(image: DynamicImage, quality: u8) -> Result<Vec<u8>, TransformError> {
    let rgb = image.into_rgb8();
    encode_jpeg_with_mozjpeg(rgb.as_raw(), rgb.width(), rgb.height(), quality)
}

fn encode_image_as_png(image: &DynamicImage) -> Result<Vec<u8>, TransformError> {
    let mut out = Vec::new();
    let encoder =
        PngEncoder::new_with_quality(&mut out, CompressionType::Best, PngFilterType::Adaptive);
    if image.color().has_alpha() {
        let rgba = image.to_rgba8();
        encoder
            .write_image(
                rgba.as_raw(),
                rgba.width(),
                rgba.height(),
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|err| TransformError::Apply(format!("encode png: {err}")))?;
    } else {
        let rgb = image.to_rgb8();
        encoder
            .write_image(
                rgb.as_raw(),
                rgb.width(),
                rgb.height(),
                image::ExtendedColorType::Rgb8,
            )
            .map_err(|err| TransformError::Apply(format!("encode png: {err}")))?;
    }
    optimize_png_losslessly(&out)
}

fn encode_image_as_webp_lossless(image: &DynamicImage) -> Result<Vec<u8>, TransformError> {
    let mut out = Vec::new();
    let encoder = WebPEncoder::new_lossless(&mut out);
    if image.color().has_alpha() {
        let rgba = image.to_rgba8();
        encoder
            .write_image(
                rgba.as_raw(),
                rgba.width(),
                rgba.height(),
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|err| TransformError::Apply(format!("encode webp: {err}")))?;
    } else {
        let rgb = image.to_rgb8();
        encoder
            .write_image(
                rgb.as_raw(),
                rgb.width(),
                rgb.height(),
                image::ExtendedColorType::Rgb8,
            )
            .map_err(|err| TransformError::Apply(format!("encode webp: {err}")))?;
    }
    Ok(out)
}

fn encode_image_as_webp_lossy(
    image: &DynamicImage,
    quality: u8,
) -> Result<Vec<u8>, TransformError> {
    let result = if image.color().has_alpha() {
        let rgba = image.to_rgba8();
        let config = fast_lossy_webp_config(quality)?;
        webp::Encoder::from_rgba(rgba.as_raw(), rgba.width(), rgba.height())
            .encode_advanced(&config)
    } else {
        let rgb = image.to_rgb8();
        let config = fast_lossy_webp_config(quality)?;
        webp::Encoder::from_rgb(rgb.as_raw(), rgb.width(), rgb.height()).encode_advanced(&config)
    };
    result
        .map(|encoded| encoded.to_vec())
        .map_err(|err| TransformError::Apply(format!("encode lossy webp: {err:?}")))
}

fn fast_lossy_webp_config(quality: u8) -> Result<webp::WebPConfig, TransformError> {
    let mut config = webp::WebPConfig::new()
        .map_err(|_| TransformError::Apply("initialize libwebp config".to_string()))?;
    config.lossless = 0;
    config.quality = f32::from(quality);
    config.method = 0;
    config.thread_level = 1;
    Ok(config)
}

fn jpegxl_speed_from_effort(effort: u8) -> Result<jpegxl_rs::encode::EncoderSpeed, TransformError> {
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
        _ => Err(TransformError::InvalidConfig(
            "jpegxl_effort must be between 1 and 10".to_string(),
        )),
    }
}

fn encode_image_as_jpegxl(
    image: &DynamicImage,
    lossless: bool,
    quality: u8,
    effort: u8,
) -> Result<Vec<u8>, TransformError> {
    let has_alpha = image.color().has_alpha();
    let (pixels, channels) = if has_alpha {
        (image.to_rgba8().into_raw(), 4)
    } else {
        (image.to_rgb8().into_raw(), 3)
    };
    let (width, height) = image.dimensions();
    let speed = jpegxl_speed_from_effort(effort)?;
    let runner = jpegxl_rs::ThreadsRunner::new(None, None).ok_or_else(|| {
        TransformError::Apply("create libjxl parallel runner: out of memory".to_string())
    })?;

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
    .map_err(|err| TransformError::Apply(format!("initialize jpeg xl encoder: {err}")))?;

    let frame = jpegxl_rs::encode::EncoderFrame::new(&pixels).num_channels(channels);
    encoder
        .encode_frame(&frame, width, height)
        .map_err(|err| TransformError::Apply(format!("encode jpeg xl: {err}")))
}

fn encode_jpeg_with_mozjpeg(
    rgb: &[u8],
    width: u32,
    height: u32,
    quality: u8,
) -> Result<Vec<u8>, TransformError> {
    std::panic::catch_unwind(|| {
        let mut compressor = Compress::new(ColorSpace::JCS_RGB);
        compressor.set_size(width as usize, height as usize);
        compressor.set_fastest_defaults();
        compressor.set_quality(quality as f32);
        let mut compressor = compressor
            .start_compress(Vec::new())
            .map_err(|err| TransformError::Apply(format!("start mozjpeg compression: {err}")))?;
        compressor
            .write_scanlines(rgb)
            .map_err(|err| TransformError::Apply(format!("encode jpeg with mozjpeg: {err}")))?;
        compressor
            .finish()
            .map_err(|err| TransformError::Apply(format!("finish mozjpeg compression: {err}")))
    })
    .map_err(|_| TransformError::Apply("mozjpeg panicked while encoding jpeg".to_string()))?
}

fn optimize_png_losslessly(bytes: &[u8]) -> Result<Vec<u8>, TransformError> {
    let mut options = Options::max_compression();
    options.strip = oxipng::StripChunks::Safe;
    oxipng::optimize_from_memory(bytes, &options)
        .map_err(|err| TransformError::Apply(format!("optimize png with oxipng: {err}")))
}

fn resize_if_needed(image: DynamicImage, max_edge_px: Option<u32>) -> DynamicImage {
    let Some(max_edge_px) = max_edge_px else {
        return image;
    };
    let (width, height) = image.dimensions();
    if width.max(height) <= max_edge_px {
        return image;
    }
    image.resize(max_edge_px, max_edge_px, FilterType::Lanczos3)
}

inventory::submit!(TransformEntry {
    factory: || Box::new(ImageCompressInputTransform),
});

inventory::submit!(TransformEntry {
    factory: || Box::new(ImageCompressOutputTransform),
});
