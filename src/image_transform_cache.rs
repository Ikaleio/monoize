use crate::media::FastCache;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

const DEFAULT_CACHE_SWEEP_INTERVAL_SECONDS: u64 = 5 * 60;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CachedImagePayload {
    pub media_type: String,
    pub data_base64: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageTransformLimits {
    pub cache_max_files: usize,
    pub cache_max_bytes: u64,
    pub cache_max_entry_bytes: u64,
    pub max_encoded_bytes: usize,
    pub max_pixels: u64,
    pub max_concurrency: usize,
}

impl Default for ImageTransformLimits {
    fn default() -> Self {
        Self::from(&crate::runtime_settings::Options::default())
    }
}

impl From<&crate::runtime_settings::Options> for ImageTransformLimits {
    fn from(o: &crate::runtime_settings::Options) -> Self {
        Self {
            cache_max_files: o.image_transform_cache_max_files,
            cache_max_bytes: o.image_transform_cache_max_bytes as u64,
            cache_max_entry_bytes: o.image_transform_cache_max_entry_bytes as u64,
            max_encoded_bytes: o.image_transform_max_encoded_bytes,
            max_pixels: o.image_transform_max_pixels as u64,
            max_concurrency: o.resources().image_transform_max_concurrency,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ImageTransformCache {
    pub(crate) fast_cache: Arc<FastCache>,
    disk_root: Option<PathBuf>,
    ttl: Duration,
    limits: ImageTransformLimits,
    write_lock: Arc<Mutex<()>>,
    metadata: Arc<Mutex<CacheMetadata>>,
    transform_permits: Arc<Semaphore>,
    pub(crate) batches: Arc<Semaphore>,
}

impl ImageTransformCache {
    pub(crate) async fn configured(o: &crate::runtime_settings::Options) -> Result<Self, String> {
        if o.storage == "memory" {
            return Ok(Self::in_memory(
                Duration::from_secs(o.image_transform_cache_ttl_seconds as u64),
                o.into(),
            ));
        }
        let root = if o.image_transform_cache_dir.is_empty() {
            default_cache_root()
        } else {
            PathBuf::from(&o.image_transform_cache_dir)
        };
        Self::new_with_limits(
            root,
            Duration::from_secs(o.image_transform_cache_ttl_seconds as u64),
            o.into(),
        )
        .await
    }

    pub(crate) fn updated(&self, o: &crate::runtime_settings::Options) -> Self {
        let limits = ImageTransformLimits::from(o);
        let ttl = Duration::from_secs(o.image_transform_cache_ttl_seconds as u64);
        Self {
            fast_cache: if ttl == self.ttl && limits == self.limits {
                self.fast_cache.clone()
            } else {
                Arc::new(FastCache::new(ttl))
            },
            ttl,
            limits,
            batches: if limits.max_concurrency == self.limits.max_concurrency {
                self.batches.clone()
            } else {
                Arc::new(Semaphore::new(limits.max_concurrency * 4))
            },
            transform_permits: if limits.max_concurrency == self.limits.max_concurrency {
                self.transform_permits.clone()
            } else {
                Arc::new(Semaphore::new(limits.max_concurrency))
            },
            ..self.clone()
        }
    }

    pub async fn new(root: PathBuf, ttl: Duration) -> Result<Self, String> {
        Self::new_with_limits(root, ttl, ImageTransformLimits::default()).await
    }

    pub async fn new_with_limits(
        root: PathBuf,
        ttl: Duration,
        limits: ImageTransformLimits,
    ) -> Result<Self, String> {
        tokio::fs::create_dir_all(&root)
            .await
            .map_err(|err| format!("create image transform cache dir {}: {err}", root.display()))?;
        remove_stale_temp_files(&root).await?;
        let mut cache = Self::in_memory(ttl, limits);
        let index = load_cache_metadata(&root, cache.limits, ttl).await?;
        *cache.metadata.lock().unwrap() = index;
        cache.disk_root = Some(root);
        Ok(cache)
    }

    pub fn in_memory(ttl: Duration, limits: ImageTransformLimits) -> Self {
        let max_concurrency = limits.max_concurrency.max(1);
        let limits = ImageTransformLimits {
            cache_max_files: limits.cache_max_files.max(1),
            cache_max_bytes: limits.cache_max_bytes.max(1),
            cache_max_entry_bytes: limits.cache_max_entry_bytes.max(1),
            max_encoded_bytes: limits.max_encoded_bytes.max(1),
            max_pixels: limits.max_pixels.max(1),
            max_concurrency,
        };
        Self {
            fast_cache: Arc::new(FastCache::new(ttl)),
            disk_root: None,
            ttl,
            limits,
            write_lock: Arc::new(Mutex::new(())),
            metadata: Arc::default(),
            transform_permits: Arc::new(Semaphore::new(max_concurrency)),
            batches: Arc::new(Semaphore::new(max_concurrency * 4)),
        }
    }

    pub fn default_cleanup_interval() -> Duration {
        Duration::from_secs(DEFAULT_CACHE_SWEEP_INTERVAL_SECONDS)
    }

    pub fn root(&self) -> &Path {
        self.disk_root.as_deref().unwrap_or_else(|| Path::new(""))
    }

    pub fn is_in_memory(&self) -> bool {
        self.disk_root.is_none()
    }

    pub fn limits(&self) -> ImageTransformLimits {
        self.limits
    }

    pub async fn acquire_transform_permit(&self) -> Result<OwnedSemaphorePermit, String> {
        self.transform_permits
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| "image transform concurrency limiter is closed".to_string())
    }

    pub async fn get(&self, key: &str) -> Result<Option<CachedImagePayload>, String> {
        if self.is_in_memory() {
            return Ok(None);
        }
        validate_cache_key(key)?;
        let Some(indexed) = self.metadata.lock().unwrap().entries.get(key).cloned() else {
            return Ok(None);
        };
        // Disk hits bypass codec permits. Bound both the JSON read buffer
        // and its decoded string even when many hits arrive together.
        let buffers =
            crate::resources::memory::Charge::acquire((indexed.bytes as usize).saturating_mul(2))
                .await?;
        let path = self.path_for(key);
        let ttl = self.ttl;
        let max_bytes = self.limits.cache_max_entry_bytes;
        let cache = self.clone();
        let key = key.to_owned();
        tokio::task::spawn_blocking(move || {
            let _buffers = buffers;
            let payload = read_cache_file(&path, indexed.bytes, max_bytes, ttl)?;
            if payload.is_some() {
                cache.metadata.lock().unwrap().touch(&key);
            } else {
                // A late reader must not remove a replacement published under the same key.
                let _guard = cache.write_lock.lock().unwrap();
                let stale = cache
                    .metadata
                    .lock()
                    .unwrap()
                    .entries
                    .get(&key)
                    .is_some_and(|entry| entry.sequence == indexed.sequence);
                if stale {
                    cache.remove_entry_locked(&key)?;
                }
            }
            Ok(payload)
        })
        .await
        .map_err(|err| format!("image cache read task join failed: {err}"))?
    }

    pub async fn write(&self, key: &str, payload: &CachedImagePayload) -> Result<(), String> {
        if self.disk_root.is_none() {
            return Ok(());
        }
        validate_cache_key(key)?;
        let encoded = serde_json::to_vec(payload)
            .map_err(|err| format!("serialize image transform cache entry: {err}"))?;
        let encoded_len = u64::try_from(encoded.len()).unwrap_or(u64::MAX);
        if encoded_len > self.limits.cache_max_entry_bytes
            || encoded_len > self.limits.cache_max_bytes
        {
            return Err(format!(
                "image transform cache entry is {encoded_len} bytes and exceeds quota"
            ));
        }

        let cache = self.clone();
        let key = key.to_owned();
        // Serialize quota enforcement and publication on the blocking worker.
        // Never hold the writer lock while waiting to be scheduled on that pool.
        tokio::task::spawn_blocking(move || {
            let _guard = cache.write_lock.lock().unwrap();
            cache.make_room_for(&key, encoded_len)?;
            let path = cache.path_for(&key);
            let tmp = cache.tmp_path_for(&key);
            let write = || std::fs::write(&tmp, &encoded);
            let result = write().or_else(|error| {
                if error.kind() != ErrorKind::NotFound {
                    return Err(error);
                }
                std::fs::create_dir_all(cache.root())?;
                write()
            });
            if let Err(err) = result.and_then(|()| std::fs::rename(&tmp, &path)) {
                let _ = std::fs::remove_file(&tmp);
                return Err(format!(
                    "publish image cache file {}: {err}",
                    path.display()
                ));
            }
            cache
                .metadata
                .lock()
                .unwrap()
                .insert(key, encoded_len, SystemTime::now());
            Ok(())
        })
        .await
        .map_err(|err| format!("image cache write task join failed: {err}"))?
    }

    fn make_room_for(&self, target_key: &str, incoming_bytes: u64) -> Result<(), String> {
        loop {
            let victim = {
                let metadata = self.metadata.lock().unwrap();
                let existing = metadata
                    .entries
                    .get(target_key)
                    .map(|entry| entry.bytes)
                    .unwrap_or(0);
                let projected_files = metadata
                    .entries
                    .len()
                    .saturating_sub(usize::from(existing > 0))
                    .saturating_add(1);
                let projected_bytes = metadata
                    .total_bytes
                    .saturating_sub(existing)
                    .saturating_add(incoming_bytes);
                if projected_files <= self.limits.cache_max_files
                    && projected_bytes <= self.limits.cache_max_bytes
                {
                    return Ok(());
                }
                metadata.oldest_except(target_key)
            };
            let Some(victim) = victim else {
                return Err("image transform cache quota exhausted".to_string());
            };
            self.remove_entry_locked(&victim)?;
        }
    }

    pub async fn cleanup_expired(&self) -> Result<u64, String> {
        let cache = self.clone();
        tokio::task::spawn_blocking(move || cache.remove_expired())
            .await
            .map_err(|err| format!("image cache cleanup task join failed: {err}"))?
    }

    fn remove_expired(&self) -> Result<u64, String> {
        let Some(root) = self.disk_root.as_deref() else {
            return Ok(0);
        };
        let _guard = self.write_lock.lock().unwrap();
        std::fs::create_dir_all(root)
            .map_err(|err| format!("ensure image transform cache dir {}: {err}", root.display()))?;
        let candidates = self
            .metadata
            .lock()
            .unwrap()
            .entries
            .iter()
            .filter(|(_, entry)| {
                is_expired(Some(entry.modified), self.ttl)
                    || entry.bytes > self.limits.cache_max_entry_bytes
            })
            .map(|(key, _)| key.clone())
            .collect::<Vec<_>>();
        let mut removed = 0_u64;
        for key in candidates {
            match self.remove_entry_locked(&key) {
                Ok(()) => removed = removed.saturating_add(1),
                Err(error) => {
                    tracing::warn!(
                        key,
                        "remove expired image transform cache file failed: {error}"
                    )
                }
            }
        }
        Ok(removed)
    }

    pub fn spawn_cleanup_task(self, interval: Duration) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(interval);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                ticker.tick().await;
                if let Err(err) = self.cleanup_expired().await {
                    tracing::warn!("image transform cache cleanup failed: {err}");
                }
            }
        })
    }

    fn path_for(&self, key: &str) -> PathBuf {
        self.root().join(format!("{key}.json"))
    }

    fn tmp_path_for(&self, key: &str) -> PathBuf {
        self.root()
            .join(format!(".{key}.tmp-{}", uuid::Uuid::new_v4().simple()))
    }

    fn remove_entry_locked(&self, key: &str) -> Result<(), String> {
        let path = self.path_for(key);
        if let Err(error) = std::fs::remove_file(&path)
            && error.kind() != ErrorKind::NotFound
        {
            return Err(format!(
                "remove image cache entry {}: {error}",
                path.display()
            ));
        }
        self.metadata.lock().unwrap().remove(key);
        Ok(())
    }
}

fn is_expired(modified: Option<SystemTime>, ttl: Duration) -> bool {
    modified
        .and_then(|modified| modified.elapsed().ok())
        .is_some_and(|age| age > ttl)
}

fn read_cache_file(
    path: &Path,
    expected_bytes: u64,
    max_bytes: u64,
    ttl: Duration,
) -> Result<Option<CachedImagePayload>, String> {
    let mut file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("open cache file {}: {err}", path.display())),
    };
    let metadata = file
        .metadata()
        .map_err(|err| format!("read cache metadata {}: {err}", path.display()))?;
    if metadata.len() != expected_bytes
        || expected_bytes > max_bytes
        || is_expired(metadata.modified().ok(), ttl)
    {
        return Ok(None);
    }
    let mut raw = Vec::with_capacity(expected_bytes as usize);
    file.read_to_end(&mut raw)
        .map_err(|err| format!("read cache file {}: {err}", path.display()))?;
    match serde_json::from_slice(&raw) {
        Ok(payload) => Ok(Some(payload)),
        Err(err) => {
            tracing::warn!(path = %path.display(), "invalid image transform cache entry: {err}");
            Ok(None)
        }
    }
}

#[derive(Debug, Clone)]
struct CacheEntry {
    bytes: u64,
    modified: SystemTime,
    sequence: u64,
}

#[derive(Debug, Default)]
struct CacheMetadata {
    entries: HashMap<String, CacheEntry>,
    lru: BTreeSet<(u64, String)>,
    total_bytes: u64,
    next_sequence: u64,
}

impl CacheMetadata {
    fn insert(&mut self, key: String, bytes: u64, modified: SystemTime) {
        self.remove(&key);
        let sequence = self.next_sequence;
        self.next_sequence = self.next_sequence.saturating_add(1);
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.lru.insert((sequence, key.clone()));
        self.entries.insert(
            key,
            CacheEntry {
                bytes,
                modified,
                sequence,
            },
        );
    }

    fn remove(&mut self, key: &str) {
        let Some(entry) = self.entries.remove(key) else {
            return;
        };
        self.total_bytes = self.total_bytes.saturating_sub(entry.bytes);
        self.lru.remove(&(entry.sequence, key.to_string()));
    }

    fn touch(&mut self, key: &str) {
        let Some(entry) = self.entries.get_mut(key) else {
            return;
        };
        self.lru.remove(&(entry.sequence, key.to_string()));
        entry.sequence = self.next_sequence;
        self.next_sequence = self.next_sequence.saturating_add(1);
        self.lru.insert((entry.sequence, key.to_string()));
    }

    fn oldest_except(&self, excluded: &str) -> Option<String> {
        self.lru
            .iter()
            .find(|(_, key)| key != excluded)
            .map(|(_, key)| key.clone())
    }
}

async fn load_cache_metadata(
    root: &Path,
    limits: ImageTransformLimits,
    ttl: Duration,
) -> Result<CacheMetadata, String> {
    let mut discovered = BTreeMap::new();
    let mut total_bytes = 0_u64;
    let mut entries = tokio::fs::read_dir(root)
        .await
        .map_err(|error| error.to_string())?;
    while let Some(entry) = entries
        .next_entry()
        .await
        .map_err(|error| error.to_string())?
    {
        let path = entry.path();
        if path.extension().and_then(|value| value.to_str()) != Some("json") {
            continue;
        }
        let Some(key) = path.file_stem().and_then(|value| value.to_str()) else {
            continue;
        };
        let metadata = entry.metadata().await.map_err(|error| error.to_string())?;
        if !metadata.is_file() {
            continue;
        }
        let modified = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let expired = modified.elapsed().ok().is_some_and(|age| age > ttl);
        if validate_cache_key(key).is_err()
            || metadata.len() > limits.cache_max_entry_bytes
            || expired
        {
            tokio::fs::remove_file(&path).await.map_err(|error| {
                format!(
                    "remove invalid image cache entry {}: {error}",
                    path.display()
                )
            })?;
            continue;
        }
        total_bytes = total_bytes.saturating_add(metadata.len());
        discovered.insert((modified, key.to_string()), (path, metadata.len()));
        while discovered.len() > limits.cache_max_files || total_bytes > limits.cache_max_bytes {
            let Some(((_, _), (path, bytes))) = discovered.pop_first() else {
                break;
            };
            tokio::fs::remove_file(&path).await.map_err(|error| {
                format!(
                    "evict startup image cache entry {}: {error}",
                    path.display()
                )
            })?;
            total_bytes = total_bytes.saturating_sub(bytes);
        }
    }
    let mut metadata = CacheMetadata::default();
    for ((modified, key), (_, bytes)) in discovered {
        metadata.insert(key, bytes, modified);
    }
    Ok(metadata)
}

fn default_cache_root() -> PathBuf {
    std::env::temp_dir()
        .join("monoize")
        .join("image-transform-cache")
}

fn validate_cache_key(key: &str) -> Result<(), String> {
    if !key.is_empty()
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        Ok(())
    } else {
        Err("invalid image transform cache key".to_string())
    }
}

async fn remove_stale_temp_files(root: &Path) -> Result<(), String> {
    let mut entries = tokio::fs::read_dir(root)
        .await
        .map_err(|error| error.to_string())?;
    while let Some(entry) = entries
        .next_entry()
        .await
        .map_err(|error| error.to_string())?
    {
        let path = entry.path();
        let is_temp = path
            .file_name()
            .and_then(|value| value.to_str())
            .is_some_and(|value| value.starts_with('.') && value.contains(".tmp-"));
        if !is_temp {
            continue;
        }
        let metadata = entry.metadata().await.map_err(|error| error.to_string())?;
        if metadata.is_file() {
            tokio::fs::remove_file(path)
                .await
                .map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}
