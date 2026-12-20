mod codec;
mod config;
mod decode;
mod fast_cache;

use crate::image_transform_cache::CachedImagePayload;
use crate::keyed_hash::Digest;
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
use codec::{compress_image_bytes_with_limit, worker_thread_count};
use config::{
    ASSISTANT_OUTPUT_IMAGES, AlphaFormat, Config, OutputFormat, REQUEST_IMAGES,
    image_compression_config_schema, parse_image_compression_config,
};
use decode::{detected_media_type, is_supported_media_type, is_universal_media_type};
pub(crate) use fast_cache::FastCache;
use fast_cache::Hit;
use serde_json::Value;
use std::any::Any;
use std::collections::HashMap;

const TRANSFORM_VERSION: &str = "image_compress:v9";

/// Migrate the single pre-1.23 format without overwriting newer routing choices.
pub(super) fn canonicalize_config(raw: &mut Value) -> bool {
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
    let cache = &context.image_transform_cache;
    let limits = cache.limits();
    let max_b64 = limits
        .max_encoded_bytes
        .saturating_add(2)
        .saturating_div(3)
        .saturating_mul(4);
    if crate::payload::text_len(base64_data) > max_b64 {
        return Ok(None);
    }
    let has_marker = crate::payload::is_spool_marker_str(base64_data);
    if has_marker
        && !crate::payload::current().is_some_and(|payload| {
            payload.parts(base64_data).all(|part| match part {
                crate::payload::Part::Disk(_) => true,
                crate::payload::Part::Inline(text) => !text.contains('~'),
            })
        })
    {
        // Unresolved markers are invalid base64, never keys for another request's image.
        return Ok(None);
    }
    let fast_key = image_digest(media_type, cfg, base64_data.as_bytes(), has_marker);
    match cache.fast_cache.get(&fast_key) {
        Some(Hit::Unchanged(corrected)) => {
            return Ok(corrected.map(|mime| ImageSource::Base64 {
                media_type: mime.to_owned(),
                data: base64_data.to_owned(),
            }));
        }
        Some(Hit::Inline { media_type, data }) => {
            return Ok(Some(ImageSource::Base64 {
                media_type: media_type.to_string(),
                data: data.to_string(),
            }));
        }
        Some(Hit::DiskKey(key)) => {
            if let Some(hit) = cache.get(&key).await.map_err(TransformError::Apply)? {
                return Ok(compressed_image_source_async(hit.media_type, hit.data_base64).await);
            }
        }
        None => {}
    }
    // Acquire concurrency permit BEFORE decoding Base64 into RAM so queued
    // requests never pin hundreds of MiB of decoded image buffers concurrently.
    let _permit = cache
        .acquire_transform_permit()
        .await
        .map_err(TransformError::Apply)?;
    let Some(original) = decode_base64_image(base64_data, limits.max_encoded_bytes).await? else {
        return Ok(None);
    };
    compress_decoded_image(cache, cfg, media_type, base64_data, fast_key, original).await
}

async fn compress_decoded_image(
    cache: &crate::image_transform_cache::ImageTransformCache,
    cfg: &Config,
    media_type: &str,
    base64_data: &str,
    fast_key: Digest,
    original: Vec<u8>,
) -> Result<Option<ImageSource>, TransformError> {
    let media_type_owned = media_type.to_owned();
    let cfg_for_key = cfg.clone();
    let (original, detected, cache_key) = tokio::task::spawn_blocking(move || {
        let detected = detected_media_type(&original);
        let source = detected.unwrap_or(&media_type_owned);
        let cache_key = hex::encode(image_digest(source, &cfg_for_key, &original, false));
        (original, detected, cache_key)
    })
    .await
    .map_err(|err| TransformError::Apply(format!("image key task join failed: {err}")))?;

    if let Some(hit) = cache.get(&cache_key).await.map_err(TransformError::Apply)? {
        drop(original);
        cache.fast_cache.remember(fast_key, &hit, Some(cache_key));
        return Ok(compressed_image_source_async(hit.media_type, hit.data_base64).await);
    }

    let limits = cache.limits();
    let media_type_for_task = detected.unwrap_or(media_type).to_owned();
    let cfg_for_task = cfg.clone();
    let max_pixels = limits.max_pixels;
    let worker_threads = worker_thread_count(limits.max_concurrency);
    let skip_if_smaller = cfg.skip_if_smaller;
    let transformed = tokio::task::spawn_blocking(move || {
        let original_len = original.len();
        let Some(transformed) = compress_image_bytes_with_limit(
            &media_type_for_task,
            original,
            &cfg_for_task,
            max_pixels,
            worker_threads,
        )?
        else {
            return Ok(None);
        };
        let keep_original_on_growth = is_universal_media_type(&media_type_for_task)
            || transformed.media_type == media_type_for_task;
        if skip_if_smaller && keep_original_on_growth && transformed.bytes.len() >= original_len {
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
        cache.fast_cache.insert(fast_key, Hit::Unchanged(None));
        return Ok(None);
    };
    let Some(data_base64) = encoded_base64 else {
        let corrected = detected.filter(|&mime| mime != media_type);
        cache.fast_cache.insert(fast_key, Hit::Unchanged(corrected));
        let Some(mime) = corrected else {
            return Ok(None);
        };
        return Ok(compressed_image_source_async(mime.to_owned(), base64_data.to_owned()).await);
    };
    let payload = CachedImagePayload {
        media_type: out_media_type,
        data_base64,
    };
    let disk_key = match cache.write(&cache_key, &payload).await {
        Ok(()) => Some(cache_key),
        Err(err) => {
            tracing::warn!("persist image transform cache entry failed: {err}");
            None
        }
    };
    cache.fast_cache.remember(fast_key, &payload, disk_key);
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

fn image_digest(media_type: &str, cfg: &Config, input: &[u8], spooled: bool) -> Digest {
    let mut hasher = crate::keyed_hash::hasher();
    hasher.update(TRANSFORM_VERSION.as_bytes());
    hasher.update(&[0]);
    hasher.update(media_type.as_bytes());
    hasher.update(&[0]);
    hasher.update(&cfg.max_edge_px.unwrap_or_default().to_le_bytes());
    hasher.update(cfg.default_format.as_str().as_bytes());
    hasher.update(&[0]);
    hasher.update(cfg.alpha_format.as_str().as_bytes());
    hasher.update(&[0]);
    hasher.update(&[
        cfg.jpeg_quality,
        cfg.jpegxl_quality,
        cfg.jpegxl_effort,
        cfg.webp_quality,
        u8::from(cfg.skip_if_smaller),
        u8::from(spooled),
    ]);
    hasher.update(input);
    crate::keyed_hash::digest(&hasher)
}

inventory::submit!(TransformEntry {
    factory: || Box::new(ImageCompressInputTransform),
});

inventory::submit!(TransformEntry {
    factory: || Box::new(ImageCompressOutputTransform),
});
