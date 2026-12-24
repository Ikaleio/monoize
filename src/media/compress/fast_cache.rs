use crate::image_transform_cache::CachedImagePayload;
use crate::keyed_hash::Digest;
use crate::resources::MIB;
use crate::resources::memory::{self, Charge, Kind};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const GENERATION_ENTRIES: usize = 16_384;

fn generation_bytes() -> usize {
    (memory::target() / 32).clamp(MIB, 256 * MIB)
}

#[derive(Clone, Debug)]
pub(in crate::media) enum Hit {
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
    // Decisions to keep the original are tiny and have no disk fallback.
    // Large encoded images should not evict them.
    unchanged: Mutex<[Generation; 2]>,
    ttl: Duration,
}

impl FastCache {
    pub(crate) fn new(ttl: Duration) -> Self {
        Self {
            generations: Mutex::default(),
            unchanged: Mutex::default(),
            ttl,
        }
    }

    pub(in crate::media) fn get(&self, key: &Digest) -> Option<Hit> {
        for pool in [&self.unchanged, &self.generations] {
            let generations = pool.lock().unwrap();
            if let Some((at, hit)) = generations.iter().find_map(|g| g.entries.get(key))
                && at.elapsed() <= self.ttl
            {
                return Some(hit.clone());
            }
        }
        None
    }

    pub(in crate::media) fn remember(
        &self,
        key: Digest,
        payload: &CachedImagePayload,
        max_inline_bytes: usize,
    ) {
        let inline_limit = max_inline_bytes.min(generation_bytes());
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

    pub(in crate::media) fn insert(&self, key: Digest, hit: Hit) {
        let pool = match hit {
            Hit::Unchanged(_) => &self.unchanged,
            Hit::Inline { .. } => &self.generations,
        };
        let limit = generation_bytes();
        let mut generations = pool.lock().unwrap();
        let [current, previous] = &mut *generations;
        if let Some((_, old)) = current.entries.remove(&key) {
            current.inline_bytes -= old.inline_bytes();
        }
        let bytes = hit.inline_bytes();
        let full =
            current.entries.len() == GENERATION_ENTRIES || current.inline_bytes + bytes > limit;
        let retired = full.then(|| std::mem::replace(previous, std::mem::take(current)));
        current.inline_bytes += bytes;
        current.entries.insert(key, (Instant::now(), hit));
        drop(generations);
        drop(retired);
    }
}
