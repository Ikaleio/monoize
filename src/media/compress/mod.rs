mod codec;
mod config;
mod decode;
mod fast_cache;

use crate::image_transform_cache::{CachedImagePayload, ImageTransformCache};
use crate::keyed_hash::Digest;
use crate::resources::memory::{Charge, Kind};
use crate::urp::{
    ImageSource, Node, NodeDelta, NodeHeader, OrdinaryRole, ToolCallType, ToolResultContent,
    UrpStreamEvent,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use codec::compress_image_bytes_with_limit;
pub use config::{
    AlphaFormat, ImageCompressConfig, OutputFormat, canonicalize_image_compress_value,
};
use decode::{detected_media_type, is_supported_media_type, is_universal_media_type};
pub(crate) use fast_cache::FastCache;
use fast_cache::Hit;
use serde_json::Value;
use std::collections::HashMap;

const TRANSFORM_VERSION: &str = "image_compress:v11";

#[derive(Default)]
pub(super) struct AssistantStreamState {
    node_kinds: HashMap<u32, StreamImageKind>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StreamImageKind {
    AssistantImage,
    FunctionToolCall,
    Other,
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

// A cold history should make progress on a few adjacent images rather than
// rejoining the tail of every other request after each image. Cache-only turns
// never join this queue. The codec semaphore still bounds live pixel buffers.
#[derive(Default)]
struct Batch {
    slot: Option<tokio::sync::OwnedSemaphorePermit>,
    remaining: usize,
}

impl Batch {
    async fn enter(&mut self, cache: &ImageTransformCache) -> Result<(), String> {
        if self.remaining == 0 {
            self.slot = None;
            self.slot = Some(
                cache
                    .batches
                    .clone()
                    .acquire_owned()
                    .await
                    .map_err(|_| "image batch limiter is closed".to_string())?,
            );
            self.remaining = 3;
        }
        self.remaining -= 1;
        Ok(())
    }
}

pub(super) async fn compress_image_nodes(
    nodes: &mut [Node],
    role: OrdinaryRole,
    cache: &ImageTransformCache,
    cfg: &ImageCompressConfig,
) -> Result<(), String> {
    if role == OrdinaryRole::User && nodes.iter().any(has_request_image_mask) {
        return Ok(());
    }
    let batch = &mut Batch::default();
    for node in nodes {
        compress_image_node(node, role, cache, cfg, batch).await?;
    }
    Ok(())
}

async fn compress_image_node(
    node: &mut Node,
    role: OrdinaryRole,
    cache: &ImageTransformCache,
    cfg: &ImageCompressConfig,
    batch: &mut Batch,
) -> Result<(), String> {
    match node {
        Node::Image {
            role: node_role,
            source,
            ..
        } if *node_role == role => {
            compress_image_source(cache, cfg, source, batch).await?;
        }
        Node::ToolResult { content, .. } => {
            for item in content {
                if let ToolResultContent::Image {
                    source, metadata, ..
                } = item
                    && !metadata.image_mask
                    && !metadata.image_markup
                {
                    compress_image_source(cache, cfg, source, batch).await?;
                }
            }
        }
        Node::ToolCall {
            tool_type: ToolCallType::Function,
            arguments,
            ..
        } => {
            compress_tool_call_arguments(cache, cfg, arguments, batch).await?;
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
    cache: &ImageTransformCache,
    cfg: &ImageCompressConfig,
    source: &mut ImageSource,
    batch: &mut Batch,
) -> Result<(), String> {
    match source {
        ImageSource::Base64 { media_type, data } => {
            if let Some(next) = compress_base64_image(cache, cfg, media_type, data, batch).await? {
                *media_type = next.media_type;
                *data = next.data_base64;
            }
        }
        ImageSource::Url { url, .. } => {
            compress_data_url(cache, cfg, url, batch).await?;
        }
        ImageSource::FileId { .. } => {}
    }
    Ok(())
}

async fn compress_data_url(
    cache: &ImageTransformCache,
    cfg: &ImageCompressConfig,
    url: &mut String,
    batch: &mut Batch,
) -> Result<bool, String> {
    let Some((mime, data)) = split_image_data_url(url) else {
        return Ok(false);
    };
    let Some(next) = compress_base64_image(cache, cfg, mime, data, batch).await? else {
        return Ok(false);
    };
    *url = format!("data:{};base64,{}", next.media_type, next.data_base64);
    Ok(true)
}

async fn compress_tool_call_arguments(
    cache: &ImageTransformCache,
    cfg: &ImageCompressConfig,
    arguments: &mut String,
    batch: &mut Batch,
) -> Result<(), String> {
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
                changed |= compress_data_url(cache, cfg, url, batch).await?;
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
                    && let Some(CachedImagePayload {
                        media_type,
                        data_base64: data,
                    }) = compress_base64_image(cache, cfg, media_type, data, batch).await?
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
        *arguments = crate::urp::tool_call_json::serialize_tool_call_json(&value)
            .map_err(|error| format!("serialize image tool arguments: {error}"))?;
    }
    Ok(())
}

pub(super) async fn compress_stream_event(
    event: &mut UrpStreamEvent,
    stream_state: &mut AssistantStreamState,
    cache: &ImageTransformCache,
    cfg: &ImageCompressConfig,
) -> Result<(), String> {
    let batch = &mut Batch::default();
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
                compress_image_source(cache, cfg, source, batch).await?;
            }
            (
                Some(StreamImageKind::FunctionToolCall),
                NodeDelta::ToolCallArguments { arguments },
            ) => {
                compress_tool_call_arguments(cache, cfg, arguments, batch).await?;
            }
            _ => {}
        },
        UrpStreamEvent::NodeDone {
            node_index, node, ..
        } => {
            compress_image_node(node, OrdinaryRole::Assistant, cache, cfg, batch).await?;
            stream_state.node_kinds.remove(&*node_index);
        }
        UrpStreamEvent::ResponseDone { output, .. } => {
            for entry in output {
                compress_image_node(&mut entry.node, OrdinaryRole::Assistant, cache, cfg, batch)
                    .await?;
            }
            stream_state.node_kinds.clear();
        }
        _ => {}
    }
    Ok(())
}

async fn decode_base64_image(
    base64_data: &str,
    max_encoded_bytes: usize,
) -> Result<Option<Vec<u8>>, String> {
    if crate::payload::has_large_text(base64_data) {
        use futures_util::StreamExt as _;
        let mut stream = std::pin::pin!(crate::payload::base64_stream(base64_data.to_owned()));
        let mut bytes = Vec::with_capacity(
            (crate::payload::text_len(base64_data) / 4 * 3).min(max_encoded_bytes),
        );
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
        .map_err(|err| format!("image decode task join failed: {err}"))?;
    Ok(decoded
        .ok()
        .filter(|bytes| bytes.len() <= max_encoded_bytes))
}

async fn compress_base64_image(
    cache: &ImageTransformCache,
    cfg: &ImageCompressConfig,
    media_type: &str,
    base64_data: &str,
    batch: &mut Batch,
) -> Result<Option<CachedImagePayload>, String> {
    if !is_supported_media_type(media_type) {
        return Ok(None);
    }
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
                crate::payload::Part::Spool(_) => true,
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
            record_lookup("unchanged");
            return Ok(corrected.map(|mime| CachedImagePayload {
                media_type: mime.to_owned(),
                data_base64: base64_data.to_owned(),
            }));
        }
        Some(Hit::Inline {
            media_type, data, ..
        }) => {
            record_lookup("inline");
            return Ok(spool_if_large(CachedImagePayload {
                media_type: media_type.to_string(),
                data_base64: data.to_string(),
            })
            .await);
        }
        None => {}
    }
    let disk_key = (!cache.is_in_memory()).then(|| {
        // Streaming JSON has already hashed the Base64 body. Only normalize
        // large inline misses, so changing storage paths keeps the same key.
        if !has_marker && base64_data.len() > crate::payload::CHUNK {
            let hash = ring::digest::digest(&ring::digest::SHA256, base64_data.as_bytes());
            let marker = crate::payload::text_marker(hash.as_ref());
            hex::encode(image_digest(media_type, cfg, marker.as_bytes(), true))
        } else {
            hex::encode(fast_key)
        }
    });
    if let Some(key) = disk_key.as_deref()
        && let Some(hit) = cache.get(key).await?
    {
        record_lookup("disk");
        cache
            .fast_cache
            .remember(fast_key, &hit, crate::payload::CHUNK);
        return Ok(spool_if_large(hit).await);
    }
    record_lookup("miss");
    let queued = std::time::Instant::now();
    batch.enter(cache).await?;
    let encoded_len = crate::payload::text_len(base64_data) / 4 * 3;
    // A bounded batch can stage small inputs while other codecs run. Large
    // images must queue before materializing any of the decoded Base64.
    let permit = if encoded_len > crate::payload::SPOOL_IO_CHUNK {
        Some(cache.acquire_transform_permit().await?)
    } else {
        None
    };
    let queue_time = queued.elapsed();
    let waiting = std::time::Instant::now();
    let input = Charge::acquire(encoded_len).await?;
    metrics::histogram!("monoize_image_memory_wait_seconds")
        .record(waiting.elapsed().as_secs_f64());
    let Some(original) = decode_base64_image(base64_data, limits.max_encoded_bytes).await? else {
        return Ok(None);
    };
    let queued = std::time::Instant::now();
    let permit = match permit {
        Some(permit) => permit,
        None => cache.acquire_transform_permit().await?,
    };
    metrics::histogram!("monoize_image_permit_wait_seconds")
        .record((queue_time + queued.elapsed()).as_secs_f64());
    compress_decoded_image(
        cache,
        cfg,
        media_type,
        base64_data,
        (fast_key, disk_key),
        original,
        (permit, input),
    )
    .await
}

async fn compress_decoded_image(
    cache: &ImageTransformCache,
    cfg: &ImageCompressConfig,
    media_type: &str,
    base64_data: &str,
    (fast_key, disk_key): (Digest, Option<String>),
    original: Vec<u8>,
    admission: (tokio::sync::OwnedSemaphorePermit, Charge),
) -> Result<Option<CachedImagePayload>, String> {
    let detected = detected_media_type(&original);
    let limits = cache.limits();
    let media_type_for_task = detected.unwrap_or(media_type).to_owned();
    let cfg_for_task = *cfg;
    let max_pixels = limits.max_pixels;
    let worker_threads = crate::runtime_settings::current()
        .resources()
        .image_transform_threads;
    let skip_if_smaller = cfg.skip_if_smaller;
    let transform = move |original: Vec<u8>, pixels: Charge| {
        let started = std::time::Instant::now();
        // Cancellation of an async caller does not stop a running codec.
        let _admission = admission;
        let _pixels = pixels;
        metrics::counter!("monoize_image_decodes_total").increment(1);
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
        metrics::histogram!("monoize_image_codec_seconds").record(started.elapsed().as_secs_f64());
        let keep_original_on_growth = is_universal_media_type(&media_type_for_task)
            || transformed.media_type == media_type_for_task;
        if skip_if_smaller && keep_original_on_growth && transformed.bytes.len() >= original_len {
            return Ok(Some((transformed.media_type, None)));
        }
        let encoded = STANDARD.encode(&transformed.bytes);
        Ok::<Option<(String, Option<String>)>, String>(Some((
            transformed.media_type,
            Some(encoded),
        )))
    };
    let transformed = run_codec(original, max_pixels, transform).await?;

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
        return Ok(spool_if_large(CachedImagePayload {
            media_type: mime.to_owned(),
            data_base64: base64_data.to_owned(),
        })
        .await);
    };
    let payload = CachedImagePayload {
        media_type: out_media_type,
        data_base64,
    };
    let max_inline_bytes = if let Some(key) = disk_key.as_deref() {
        let started = std::time::Instant::now();
        if let Err(err) = cache.write(key, &payload).await {
            tracing::warn!("persist image transform cache entry failed: {err}");
        }
        metrics::histogram!("monoize_image_cache_write_seconds")
            .record(started.elapsed().as_secs_f64());
        crate::payload::CHUNK
    } else {
        limits.cache_max_entry_bytes.min(8 * 1024 * 1024) as usize
    };
    cache
        .fast_cache
        .remember(fast_key, &payload, max_inline_bytes);
    Ok(spool_if_large(payload).await)
}

// Probe and run the codec on one worker in the common case. When pixels
// cannot be reserved immediately, release the worker before waiting for RAM.
async fn run_codec<T, F>(
    original: Vec<u8>,
    max_pixels: u64,
    transform: F,
) -> Result<Option<T>, String>
where
    F: FnOnce(Vec<u8>, Charge) -> Result<Option<T>, String> + Send + 'static,
    T: Send + 'static,
{
    let queued = std::time::Instant::now();
    let outcome = tokio::task::spawn_blocking(move || {
        metrics::histogram!("monoize_image_blocking_queue_seconds")
            .record(queued.elapsed().as_secs_f64());
        let Some(work) = decode::working_bytes(&original, max_pixels) else {
            metrics::counter!("monoize_image_decode_skipped_total").increment(1);
            return Ok(Ok(None));
        };
        let waiting = std::time::Instant::now();
        let Some(pixels) = Charge::reserve(Kind::Work, work) else {
            return Err((work, original, transform));
        };
        metrics::histogram!("monoize_image_memory_wait_seconds")
            .record(waiting.elapsed().as_secs_f64());
        Ok(transform(original, pixels))
    })
    .await
    .map_err(|e| e.to_string())?;
    let (work, original, transform) = match outcome {
        Ok(result) => return result,
        Err(pending) => pending,
    };
    let waiting = std::time::Instant::now();
    let pixels = Charge::acquire(work).await?;
    metrics::histogram!("monoize_image_memory_wait_seconds")
        .record(waiting.elapsed().as_secs_f64());
    tokio::task::spawn_blocking(move || transform(original, pixels))
        .await
        .map_err(|e| e.to_string())?
}

async fn spool_if_large(image: CachedImagePayload) -> Option<CachedImagePayload> {
    let CachedImagePayload {
        media_type,
        data_base64: mut data,
    } = image;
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
    Some(CachedImagePayload {
        media_type,
        data_base64: data,
    })
}

fn record_lookup(result: &'static str) {
    metrics::counter!("monoize_image_cache_total", "result" => result).increment(1);
}

fn image_digest(
    media_type: &str,
    cfg: &ImageCompressConfig,
    input: &[u8],
    spooled: bool,
) -> Digest {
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
