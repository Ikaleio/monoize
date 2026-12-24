//! Makes images smaller, and remembers the results.

mod arguments;
mod codec;
mod config;
mod decode;
mod fast_cache;
mod job;

pub(super) use arguments::{Calls, in_nodes};
pub use config::{
    AlphaFormat, ImageCompressConfig, OutputFormat, canonicalize_image_compress_value,
};
pub(crate) use fast_cache::FastCache;
pub(in crate::media) use fast_cache::Hit;

use super::bytes::infer_mime;
use super::spots::Spot;
use crate::image_transform_cache::{CachedImagePayload, ImageTransformCache};
use crate::keyed_hash::Digest;
use crate::payload;
use crate::urp::{Medium, Role, Source};
use decode::is_supported_media_type;
use job::{Job, spool_if_large};

/// Part of every cache key. A new version forgets all earlier results.
const TRANSFORM_VERSION: &str = "image_compress:v11";

/// Compresses the images of one request, one response or one batch of events.
pub(super) struct Compressor<'a> {
    cache: &'a ImageTransformCache,
    config: &'a ImageCompressConfig,
    batch: Batch,
}

/// A cold history makes progress on a few adjacent images at a time, and does not go to the end of
/// the queue after each one. A turn whose images are all known never joins the queue. The codec
/// semaphore still bounds the live pixel buffers.
#[derive(Default)]
struct Batch {
    slot: Option<tokio::sync::OwnedSemaphorePermit>,
    remaining: usize,
}

impl Batch {
    async fn enter(&mut self, cache: &ImageTransformCache) -> Result<(), String> {
        if self.remaining == 0 {
            self.slot = None;
            let slot = cache.batches.clone().acquire_owned().await;
            self.slot = Some(slot.map_err(|_| "image batch limiter is closed".to_string())?);
            self.remaining = 3;
        }
        self.remaining -= 1;
        Ok(())
    }
}

impl<'a> Compressor<'a> {
    pub(super) fn new(cache: &'a ImageTransformCache, config: &'a ImageCompressConfig) -> Self {
        Self {
            cache,
            config,
            batch: Batch::default(),
        }
    }

    /// Compresses the images that `author` or a tool wrote. Returns whether one changed.
    pub(super) async fn spots(
        &mut self,
        spots: &mut [Spot<'_>],
        author: &Role,
    ) -> Result<bool, String> {
        let mut changed = false;
        for spot in spots {
            let wanted = spot.role == author || *spot.role == Role::Tool;
            if !wanted || spot.medium != Medium::Image {
                continue;
            }
            let Source::Inline { data } = &*spot.source else {
                continue;
            };
            let named = spot.media_type.as_deref();
            let Some(media_type) = named.or_else(|| infer_mime(data, None)) else {
                continue;
            };
            if let Some(image) = self.image(media_type, data).await? {
                spot.replace(Some(image.media_type), image.data_base64);
                changed = true;
            }
        }
        Ok(changed)
    }

    /// The new form of an image, or its real type when only that was wrong. `None` keeps it.
    async fn image(
        &mut self,
        media_type: &str,
        data: &str,
    ) -> Result<Option<CachedImagePayload>, String> {
        let limits = self.cache.limits();
        let max_base64 = limits
            .max_encoded_bytes
            .saturating_add(2)
            .saturating_div(3)
            .saturating_mul(4);
        if !is_supported_media_type(media_type) || payload::text_len(data) > max_base64 {
            return Ok(None);
        }
        let spooled = payload::is_spool_marker_str(data);
        if spooled && !is_resolved(data) {
            return Ok(None);
        }
        let fast_key = image_digest(media_type, self.config, data.as_bytes(), spooled);
        match self.cache.fast_cache.get(&fast_key) {
            Some(Hit::Unchanged(corrected)) => {
                record_lookup("unchanged");
                return Ok(corrected.map(|media_type| CachedImagePayload {
                    media_type: media_type.to_owned(),
                    data_base64: data.to_owned(),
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
        let disk_key = (!self.cache.is_in_memory())
            .then(|| self.disk_key(media_type, data, spooled, fast_key));
        if let Some(key) = disk_key.as_deref()
            && let Some(hit) = self.cache.get(key).await?
        {
            record_lookup("disk");
            self.cache
                .fast_cache
                .remember(fast_key, &hit, payload::CHUNK);
            return Ok(spool_if_large(hit).await);
        }
        record_lookup("miss");
        let job = Job {
            cache: self.cache,
            config: self.config,
            media_type,
            data,
            fast_key,
            disk_key,
        };
        job.run(&mut self.batch).await
    }

    /// The same image has the same key inline and on disk. The reference to a file already holds
    /// the hash of the text, so only a large inline text has to be hashed for this.
    fn disk_key(&self, media_type: &str, data: &str, spooled: bool, fast_key: Digest) -> String {
        if spooled || data.len() <= payload::CHUNK {
            return hex::encode(fast_key);
        }
        let hash = ring::digest::digest(&ring::digest::SHA256, data.as_bytes());
        let marker = payload::text_marker(hash.as_ref());
        hex::encode(image_digest(
            media_type,
            self.config,
            marker.as_bytes(),
            true,
        ))
    }
}

/// Whether every reference in the text belongs to this request. Any other one is no Base64, and
/// must never be the key to the image of another request.
fn is_resolved(data: &str) -> bool {
    payload::current().is_some_and(|payload| {
        payload.parts(data).all(|part| match part {
            payload::Part::Spool(_) => true,
            payload::Part::Inline(text) => !text.contains('~'),
        })
    })
}

fn record_lookup(result: &'static str) {
    metrics::counter!("monoize_image_cache_total", "result" => result).increment(1);
}

fn image_digest(
    media_type: &str,
    config: &ImageCompressConfig,
    input: &[u8],
    spooled: bool,
) -> Digest {
    let mut hasher = crate::keyed_hash::hasher();
    for text in [TRANSFORM_VERSION, media_type] {
        hasher.update(text.as_bytes());
        hasher.update(&[0]);
    }
    hasher.update(&config.max_edge_px.unwrap_or_default().to_le_bytes());
    for text in [config.default_format.as_str(), config.alpha_format.as_str()] {
        hasher.update(text.as_bytes());
        hasher.update(&[0]);
    }
    hasher.update(&[
        config.jpeg_quality,
        config.jpegxl_quality,
        config.jpegxl_effort,
        config.webp_quality,
        u8::from(config.skip_if_smaller),
        u8::from(spooled),
    ]);
    hasher.update(input);
    crate::keyed_hash::digest(&hasher)
}
