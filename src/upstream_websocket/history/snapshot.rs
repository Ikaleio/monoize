use super::*;
use crate::payload::Snapshot;
use ring::digest::{Context as Sha, SHA256};
use std::io::{self, Write};
use std::sync::{LazyLock, Mutex};

static WS_SNAPSHOT_USED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn ws_snapshot_budget() -> usize {
    let settings = crate::runtime_settings::current();
    settings
        .responses_ws_shared_queue_max_bytes
        .max(settings.responses_ws_history_max_bytes)
}

/// Stores compact WS bytes in memory bounded by the configured WS shared queue budget.
pub(crate) fn save_ws_snapshot(bytes: Vec<u8>) -> io::Result<Snapshot> {
    Snapshot::with_budget(bytes, true, &WS_SNAPSHOT_USED, ws_snapshot_budget())
}

/// Stores short-lived WS bytes in memory without zstd compression, avoiding
/// compression CPU on ephemeral buffers (such as pre-`response.created`
/// replay backups dropped milliseconds later).
pub(in crate::upstream_websocket) fn save_ws_snapshot_raw(bytes: Vec<u8>) -> io::Result<Snapshot> {
    Snapshot::with_budget(bytes, false, &WS_SNAPSHOT_USED, ws_snapshot_budget())
}

pub(in crate::upstream_websocket) type Digest = [u8; 32];
static INDEX_BYTES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub(in crate::upstream_websocket) fn reserve(bytes: usize) -> Option<ByteCharge> {
    ByteCharge::reserve(
        &INDEX_BYTES,
        bytes,
        crate::runtime_settings::current().responses_ws_prefix_index_max_bytes,
    )
}

pub(super) struct Sink {
    pub(super) hash: Sha,
    pub(super) bytes: usize,
}

impl Sink {
    pub(super) fn new() -> Self {
        Self {
            hash: Sha::new(&SHA256),
            bytes: 0,
        }
    }

    pub(super) fn finish(&mut self) -> Digest {
        let hash = std::mem::replace(&mut self.hash, Sha::new(&SHA256));
        hash.finish().as_ref().try_into().expect("SHA-256 size")
    }
}

impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.bytes += buf.len();
        self.hash.update(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Digests the `serde_json` serialization of `value`. Nested
/// `serde_json::Value` objects keep insertion order here; digests that must
/// ignore key order write them with `sorted_digest` instead.
pub(in crate::upstream_websocket) fn digest(value: &impl serde::Serialize) -> Digest {
    let mut sink = Sink::new();
    serde_json::to_writer(&mut sink, value).expect("JSON digest");
    sink.finish()
}

/// Digests the bytes produced by `write`, which emits JSON objects through
/// `write_json_sorted` so the result is independent of map insertion order.
pub(super) fn sorted_digest(write: impl FnOnce(&mut Sink) -> io::Result<()>) -> Digest {
    let mut sink = Sink::new();
    write(&mut sink).expect("JSON digest");
    sink.finish()
}

/// Per-generation capacity for memoized spooled item `(digest, expanded_bytes)`.
/// Two generations hold up to 131,072 entries (~10–13 MiB worst-case) with
/// hit promotion from `previous` into `current`, keeping all 4,096 × 16+
/// multi-turn spooled items hot without FIFO thrashing or cold SSD re-reads.
const SPOOL_ITEM_HASH_GEN_CAP: usize = 65_536;

#[derive(Default)]
struct SpoolItemHashCache {
    current: HashMap<Digest, (Digest, usize)>,
    previous: HashMap<Digest, (Digest, usize)>,
}

impl SpoolItemHashCache {
    fn get(&mut self, key: &Digest) -> Option<(Digest, usize)> {
        if let Some(&hit) = self.current.get(key) {
            return Some(hit);
        }
        if let Some(&hit) = self.previous.get(key) {
            self.insert(*key, hit);
            return Some(hit);
        }
        None
    }

    fn insert(&mut self, key: Digest, value: (Digest, usize)) {
        if self.current.len() >= SPOOL_ITEM_HASH_GEN_CAP && !self.current.contains_key(&key) {
            self.previous = std::mem::take(&mut self.current);
        }
        self.current.insert(key, value);
    }
}

static SPOOL_ITEM_HASH_CACHE: LazyLock<Mutex<SpoolItemHashCache>> = LazyLock::new(Default::default);

pub(super) fn combine_mark_hash(head: Digest, item_hash: Digest) -> Digest {
    let mut sha = Sha::new(&SHA256);
    sha.update(&head);
    sha.update(&item_hash);
    sha.finish().as_ref().try_into().expect("SHA-256 size")
}

/// An assistant message with an empty `logprobs` list on an output text part,
/// without those lists. Clients may echo the list or omit it; either way the
/// message carries the same context, so history digests must not tell them apart.
fn without_empty_logprobs(item: &Value) -> Option<(Value, usize)> {
    let empty = |part: &Value| {
        part.get("logprobs")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
    };
    let parts = item
        .get("content")
        .and_then(Value::as_array)
        .filter(|_| item.get("role").and_then(Value::as_str) == Some("assistant"))?;
    let removed = parts.iter().filter(|part| empty(part)).count();
    if removed == 0 {
        return None;
    }
    let mut item = item.clone();
    for part in item["content"].as_array_mut()? {
        if empty(part) {
            part.as_object_mut()?.shift_remove("logprobs");
        }
    }
    Some((item, removed))
}

/// Computes `(item_digest, expanded_json_bytes)` for one input/output item,
/// resolving any active spool markers via `payload` so inline fast-path strings
/// and disk-spooled strings ALWAYS produce identical prefix hashes.
///
/// For items referencing active spool markers (which already embed the SHA-256
/// of the spooled bytes), memoizes `(item_digest, expanded_json_bytes)` keyed by
/// the unexpanded item JSON digest + resolved spool byte count so Turn 1+
/// continuations never re-read or re-hash multi-MiB prior-turn spool files.
pub(super) fn hash_item_with_payload(
    writer: &mut io::BufWriter<Sink>,
    item: &Value,
    payload: Option<&crate::payload::Payload>,
) -> (Digest, usize) {
    if let Some((stripped, removed)) = without_empty_logprobs(item) {
        let (hash, bytes) = hash_item_with_payload(writer, &stripped, payload);
        // Each removed member was `,"logprobs":[]` in the compact JSON.
        return (hash, bytes + removed * r#","logprobs":[]"#.len());
    }
    if payload.is_some() {
        let spool_bytes = crate::payload::ws_spool_bytes(item);
        if spool_bytes > 0 {
            let mut key_sink = Sink::new();
            key_sink.hash.update(&(spool_bytes as u64).to_le_bytes());
            crate::payload::write_json_sorted(&mut key_sink, item, None).expect("JSON item key");
            let key = key_sink.finish();
            if let Ok(mut cache) = SPOOL_ITEM_HASH_CACHE.lock()
                && let Some(hit) = cache.get(&key)
            {
                return hit;
            }
            let before_bytes = writer.get_ref().bytes;
            crate::payload::write_json_sorted(&mut *writer, item, payload).expect("JSON item");
            writer.flush().expect("digest item");
            let item_bytes = writer.get_ref().bytes - before_bytes;
            let item_hash = writer.get_mut().finish();
            if let Ok(mut cache) = SPOOL_ITEM_HASH_CACHE.lock() {
                cache.insert(key, (item_hash, item_bytes));
            }
            return (item_hash, item_bytes);
        }
    }
    let before_bytes = writer.get_ref().bytes;
    crate::payload::write_json_sorted(&mut *writer, item, payload).expect("JSON item");
    writer.flush().expect("digest item");
    let item_bytes = writer.get_ref().bytes - before_bytes;
    let item_hash = writer.get_mut().finish();
    (item_hash, item_bytes)
}

pub(super) fn extend_with_payload(
    writer: &mut io::BufWriter<Sink>,
    head: Digest,
    item: &Value,
    payload: Option<&crate::payload::Payload>,
) -> (Digest, usize) {
    let (item_hash, item_bytes) = hash_item_with_payload(writer, item, payload);
    (combine_mark_hash(head, item_hash), item_bytes)
}
