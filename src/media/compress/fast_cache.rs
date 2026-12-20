use crate::image_transform_cache::CachedImagePayload;
use crate::keyed_hash::Digest;
use crate::resources::memory::{Charge, Kind};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const GENERATION_ENTRIES: usize = 4096;
const GENERATION_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Debug)]
pub(super) enum Hit {
    // Keeping the bytes may still require correcting a mislabeled MIME type.
    Unchanged(Option<&'static str>),
    Inline {
        media_type: Arc<str>,
        data: Arc<str>,
        _charge: Arc<Charge>,
    },
}

impl Hit {
    fn inline_bytes(&self) -> usize {
        match self {
            Self::Inline { data, .. } => data.len(),
            _ => 0,
        }
    }
}

#[derive(Debug, Default)]
struct Generation {
    entries: HashMap<Digest, (Instant, Hit)>,
    inline_bytes: usize,
}

#[derive(Debug)]
pub(crate) struct FastCache {
    generations: Mutex<[Generation; 2]>,
    ttl: Duration,
}

impl FastCache {
    pub(crate) fn new(ttl: Duration) -> Self {
        Self {
            generations: Mutex::default(),
            ttl,
        }
    }

    pub(super) fn get(&self, key: &Digest) -> Option<Hit> {
        let generations = self.generations.lock().unwrap();
        let (at, hit) = generations
            .iter()
            .find_map(|generation| generation.entries.get(key))?;
        (at.elapsed() <= self.ttl).then(|| hit.clone())
    }

    pub(super) fn remember(
        &self,
        key: Digest,
        payload: &CachedImagePayload,
        max_inline_bytes: usize,
    ) {
        let inline_limit = max_inline_bytes.min(GENERATION_BYTES);
        let hit = if payload.data_base64.len() <= inline_limit
            && let Some(charge) = Charge::reserve(Kind::Cache, payload.data_base64.len())
        {
            Hit::Inline {
                media_type: Arc::from(payload.media_type.as_str()),
                data: Arc::from(payload.data_base64.as_str()),
                _charge: Arc::new(charge),
            }
        } else {
            return;
        };
        self.insert(key, hit);
    }

    pub(super) fn insert(&self, key: Digest, hit: Hit) {
        let mut generations = self.generations.lock().unwrap();
        let [current, previous] = &mut *generations;
        if let Some((_, old)) = current.entries.remove(&key) {
            current.inline_bytes -= old.inline_bytes();
        }
        let bytes = hit.inline_bytes();
        let full = current.entries.len() == GENERATION_ENTRIES
            || current.inline_bytes + bytes > GENERATION_BYTES;
        let retired = full.then(|| std::mem::replace(previous, std::mem::take(current)));
        current.inline_bytes += bytes;
        current.entries.insert(key, (Instant::now(), hit));
        drop(generations);
        drop(retired);
    }
}
