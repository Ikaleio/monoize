//! Runs the codec on one image that no cache knows.

use super::codec::compress_image_bytes_with_limit;
use super::decode::{is_universal_media_type, working_bytes};
use super::{Batch, Hit, ImageCompressConfig};
use crate::image_transform_cache::{CachedImagePayload, ImageTransformCache};
use crate::keyed_hash::Digest;
use crate::media::bytes::sniff;
use crate::payload;
use crate::resources::memory::{Charge, Kind};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use futures_util::StreamExt as _;
use std::io::Write as _;
use std::time::{Duration, Instant};
use tokio::sync::OwnedSemaphorePermit;

pub(super) struct Job<'a> {
    pub(super) cache: &'a ImageTransformCache,
    pub(super) config: &'a ImageCompressConfig,
    pub(super) media_type: &'a str,
    pub(super) data: &'a str,
    pub(super) fast_key: Digest,
    pub(super) disk_key: Option<String>,
}

/// What the codec made of an image.
struct Transformed {
    media_type: String,
    /// `None` when the image was already the smaller one.
    base64: Option<String>,
}

impl Job<'_> {
    pub(super) async fn run(self, batch: &mut Batch) -> Result<Option<CachedImagePayload>, String> {
        let queued = Instant::now();
        batch.enter(self.cache).await?;
        let size = payload::text_len(self.data) / 4 * 3;
        // A batch can decode small images while other codecs run. A large one has to wait for the
        // codec before its bytes take up memory.
        let early = if size > payload::SPOOL_IO_CHUNK {
            Some(self.cache.acquire_transform_permit().await?)
        } else {
            None
        };
        let queue_time = queued.elapsed();
        let waiting = Instant::now();
        let input = Charge::acquire(size).await?;
        record("monoize_image_memory_wait_seconds", waiting.elapsed());
        let max_bytes = self.cache.limits().max_encoded_bytes;
        let Some(original) = decode_base64(self.data, max_bytes).await? else {
            return Ok(None);
        };
        let queued = Instant::now();
        let permit = match early {
            Some(permit) => permit,
            None => self.cache.acquire_transform_permit().await?,
        };
        let queue_time = queue_time + queued.elapsed();
        record("monoize_image_permit_wait_seconds", queue_time);

        let real_type = sniff(&original);
        let transformed = self.transform(original, real_type, (permit, input)).await?;
        self.keep(transformed, real_type).await
    }

    async fn transform(
        &self,
        original: Vec<u8>,
        real_type: Option<&'static str>,
        admission: (OwnedSemaphorePermit, Charge),
    ) -> Result<Option<Transformed>, String> {
        let media_type = real_type.unwrap_or(self.media_type).to_owned();
        let config = *self.config;
        let max_pixels = self.cache.limits().max_pixels;
        let threads = crate::runtime_settings::current()
            .resources()
            .image_transform_threads;
        let work = move |original: Vec<u8>, pixels: Charge| {
            // The codec goes on when its caller is gone, so it holds its own admission.
            let _admission = (admission, pixels);
            let started = Instant::now();
            metrics::counter!("monoize_image_decodes_total").increment(1);
            let original_len = original.len();
            let Some(image) = compress_image_bytes_with_limit(
                &media_type,
                original,
                &config,
                max_pixels,
                threads,
            )?
            else {
                return Ok(None);
            };
            record("monoize_image_codec_seconds", started.elapsed());
            // An image that only some models can read changes also when it grows.
            let may_stay = is_universal_media_type(&media_type) || image.media_type == media_type;
            let grew = image.bytes.len() >= original_len;
            let stays = config.skip_if_smaller && may_stay && grew;
            Ok(Some(Transformed {
                base64: (!stays).then(|| STANDARD.encode(&image.bytes)),
                media_type: image.media_type,
            }))
        };
        run_codec(original, max_pixels, work).await
    }

    /// Remembers the result.
    async fn keep(
        self,
        transformed: Option<Transformed>,
        real_type: Option<&'static str>,
    ) -> Result<Option<CachedImagePayload>, String> {
        let memory = &self.cache.fast_cache;
        let Some(Transformed { media_type, base64 }) = transformed else {
            memory.insert(self.fast_key, Hit::Unchanged(None));
            return Ok(None);
        };
        let Some(data_base64) = base64 else {
            let corrected = real_type.filter(|known| *known != self.media_type);
            memory.insert(self.fast_key, Hit::Unchanged(corrected));
            let Some(media_type) = corrected else {
                return Ok(None);
            };
            return Ok(spool_if_large(CachedImagePayload {
                media_type: media_type.to_owned(),
                data_base64: self.data.to_owned(),
            })
            .await);
        };
        let image = CachedImagePayload {
            media_type,
            data_base64,
        };
        let max_inline_bytes = match self.disk_key.as_deref() {
            Some(key) => {
                let started = Instant::now();
                if let Err(error) = self.cache.write(key, &image).await {
                    tracing::warn!("persist image transform cache entry failed: {error}");
                }
                record("monoize_image_cache_write_seconds", started.elapsed());
                payload::CHUNK
            }
            None => self
                .cache
                .limits()
                .cache_max_entry_bytes
                .min(8 * 1024 * 1024) as usize,
        };
        memory.remember(self.fast_key, &image, max_inline_bytes);
        Ok(spool_if_large(image).await)
    }
}

/// `None` when the text is not Base64 or holds too much.
async fn decode_base64(data: &str, max_bytes: usize) -> Result<Option<Vec<u8>>, String> {
    if payload::has_large_text(data) {
        let mut stream = std::pin::pin!(payload::base64_stream(data.to_owned()));
        let mut bytes = Vec::with_capacity((payload::text_len(data) / 4 * 3).min(max_bytes));
        while let Some(chunk) = stream.next().await {
            let Ok(chunk) = chunk else {
                return Ok(None);
            };
            if bytes.len().saturating_add(chunk.len()) > max_bytes {
                return Ok(None);
            }
            bytes.extend_from_slice(&chunk);
        }
        return Ok(Some(bytes));
    }
    let data = data.to_owned();
    let decoded = tokio::task::spawn_blocking(move || STANDARD.decode(&data))
        .await
        .map_err(|error| format!("image decode task join failed: {error}"))?;
    Ok(decoded.ok().filter(|bytes| bytes.len() <= max_bytes))
}

/// Measures the image and runs `work` on the same worker. When the memory for the pixels is not
/// free at once, it gives the worker back before it waits.
async fn run_codec<T, F>(original: Vec<u8>, max_pixels: u64, work: F) -> Result<Option<T>, String>
where
    F: FnOnce(Vec<u8>, Charge) -> Result<Option<T>, String> + Send + 'static,
    T: Send + 'static,
{
    let queued = Instant::now();
    let outcome = tokio::task::spawn_blocking(move || {
        record("monoize_image_blocking_queue_seconds", queued.elapsed());
        let Some(size) = working_bytes(&original, max_pixels) else {
            metrics::counter!("monoize_image_decode_skipped_total").increment(1);
            return Ok(Ok(None));
        };
        let waiting = Instant::now();
        let Some(pixels) = Charge::reserve(Kind::Work, size) else {
            return Err((size, original, work));
        };
        record("monoize_image_memory_wait_seconds", waiting.elapsed());
        Ok(work(original, pixels))
    })
    .await
    .map_err(|error| error.to_string())?;
    let (size, original, work) = match outcome {
        Ok(result) => return result,
        Err(pending) => pending,
    };
    let waiting = Instant::now();
    let pixels = Charge::acquire(size).await?;
    record("monoize_image_memory_wait_seconds", waiting.elapsed());
    tokio::task::spawn_blocking(move || work(original, pixels))
        .await
        .map_err(|error| error.to_string())?
}

/// Moves a large image to disk. `None` when that fails, and the original then stays.
pub(super) async fn spool_if_large(mut image: CachedImagePayload) -> Option<CachedImagePayload> {
    if image.data_base64.len() <= payload::CHUNK {
        return Some(image);
    }
    let Some(scope) = payload::current() else {
        return Some(image);
    };
    let data = std::mem::take(&mut image.data_base64);
    let written = tokio::task::spawn_blocking(move || -> std::io::Result<String> {
        let mut file = payload::SpoolWriter::new()?;
        file.write_all(data.as_bytes())?;
        Ok(scope.insert(file.finish()?))
    })
    .await
    .unwrap_or_else(|error| Err(std::io::Error::other(error)));
    match written {
        Ok(reference) => {
            image.data_base64 = reference;
            Some(image)
        }
        Err(error) => {
            tracing::warn!(%error, "keep the original image, because its new form cannot be stored");
            None
        }
    }
}

fn record(name: &'static str, time: Duration) {
    metrics::histogram!(name).record(time.as_secs_f64());
}
