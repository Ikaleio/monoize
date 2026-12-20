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
        .min(crate::resources::memory::target())
}

type Reclaimer = fn(&dyn Fn() -> bool);

static RECLAIMER: std::sync::OnceLock<Reclaimer> = std::sync::OnceLock::new();

/// Installs the hook that evicts cached continuations when WS snapshot memory runs out.
pub(crate) fn set_ws_snapshot_reclaimer(reclaim: Reclaimer) {
    let _ = RECLAIMER.set(reclaim);
}

fn save(bytes: Vec<u8>, compress: bool) -> io::Result<Snapshot> {
    let budget = ws_snapshot_budget();
    // The raw size bounds the stored size, so this frees enough before packing.
    let raw = bytes.len();
    let fits = || {
        WS_SNAPSHOT_USED
            .load(std::sync::atomic::Ordering::Relaxed)
            .saturating_add(raw)
            <= budget
            && raw <= crate::resources::memory::cache_room()
    };
    if !fits()
        && let Some(reclaim) = RECLAIMER.get()
    {
        reclaim(&fits);
    }
    Snapshot::with_budget(bytes, compress, &WS_SNAPSHOT_USED, budget)
}

/// Stores compact WS bytes in memory bounded by the configured WS shared queue budget.
pub(crate) fn save_ws_snapshot(bytes: Vec<u8>) -> io::Result<Snapshot> {
    save(bytes, true)
}

/// Stores short-lived WS bytes in memory without zstd compression, avoiding
/// compression CPU on ephemeral buffers (such as pre-`response.created`
/// replay backups dropped milliseconds later).
pub(crate) fn save_ws_snapshot_raw(bytes: Vec<u8>) -> io::Result<Snapshot> {
    save(bytes, false)
}

/// Reserves `raw` bytes against the WS snapshot budget (triggering eviction
/// if needed) so in-memory lazy replay backups obey the exact same RAM cap
/// without eagerly serializing multi-MiB JSON trees before `response.created`.
pub(in crate::upstream_websocket) fn reserve_ws_snapshot_bytes(raw: usize) -> Option<ByteCharge> {
    let budget = ws_snapshot_budget();
    let fits = || {
        WS_SNAPSHOT_USED
            .load(std::sync::atomic::Ordering::Relaxed)
            .saturating_add(raw)
            <= budget
            && raw <= crate::resources::memory::cache_room()
    };
    if !fits()
        && let Some(reclaim) = RECLAIMER.get()
    {
        reclaim(&fits);
    }
    ByteCharge::reserve(&WS_SNAPSHOT_USED, raw, budget)
}

pub(in crate::upstream_websocket) type Digest = crate::keyed_hash::Digest;
static INDEX_BYTES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub(crate) fn publish_history_usage() {
    use std::sync::atomic::Ordering::Relaxed;
    metrics::gauge!("monoize_responses_prefix_bytes").set(INDEX_BYTES.load(Relaxed) as f64);
    metrics::gauge!("monoize_responses_snapshot_bytes").set(WS_SNAPSHOT_USED.load(Relaxed) as f64);
}

pub(in crate::upstream_websocket) fn reserve(bytes: usize) -> Option<ByteCharge> {
    let charge = ByteCharge::reserve(
        &INDEX_BYTES,
        bytes,
        crate::runtime_settings::current()
            .responses_ws_prefix_index_max_bytes
            .min(crate::resources::memory::target()),
    );
    if charge.is_none() {
        metrics::counter!("monoize_responses_index_rejections_total").increment(1);
    }
    charge
}

/// Keyed xxh3-128 over everything written: prefix, item and route digests.
pub(super) struct Sink {
    pub(super) hash: xxhash_rust::xxh3::Xxh3,
    pub(super) bytes: usize,
}

impl Sink {
    pub(super) fn new() -> Self {
        Self {
            hash: crate::keyed_hash::hasher(),
            bytes: 0,
        }
    }

    pub(super) fn finish(&mut self) -> Digest {
        let digest = crate::keyed_hash::digest(&self.hash);
        self.hash.reset();
        digest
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

/// SHA-256 over a tool-call sequence. Unlike `Sink`, its state can be saved
/// and resumed: a later turn extends the digest of its parent's calls, which
/// must equal the digest of the whole sequence written in one pass.
pub(super) struct CallSink(Sha);

impl CallSink {
    pub(super) fn new() -> Self {
        Self(Sha::new(&SHA256))
    }

    pub(super) fn resume(state: Sha) -> Self {
        Self(state)
    }

    pub(super) fn state(&self) -> Sha {
        self.0.clone()
    }

    pub(super) fn finish(self) -> Digest {
        self.0.finish().as_ref()[..size_of::<Digest>()]
            .try_into()
            .expect("digest size")
    }
}

impl Write for CallSink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.update(buf);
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

/// Two generations hold up to 131,072 spooled item projections with
/// hit promotion from `previous` into `current`, keeping all 4,096 × 16+
/// multi-turn spooled items hot without FIFO thrashing or cold SSD re-reads.
const SPOOL_ITEM_HASH_GEN_CAP: usize = 65_536;

#[derive(Clone, Copy)]
struct SpoolHashes {
    strict: Digest,
    bytes: usize,
    projected: Option<canonical::Item>,
    signature: Option<Digest>,
}

#[derive(Default)]
struct SpoolItemHashCache {
    current: HashMap<Digest, SpoolHashes>,
    previous: HashMap<Digest, SpoolHashes>,
}

impl SpoolItemHashCache {
    fn get(&mut self, key: &Digest) -> Option<SpoolHashes> {
        if let Some(&hit) = self.current.get(key) {
            return Some(hit);
        }
        if let Some(&hit) = self.previous.get(key) {
            self.insert(*key, hit);
            return Some(hit);
        }
        None
    }

    fn insert(&mut self, key: Digest, value: SpoolHashes) {
        if self.current.len() >= SPOOL_ITEM_HASH_GEN_CAP && !self.current.contains_key(&key) {
            self.previous = std::mem::take(&mut self.current);
        }
        self.current.insert(key, value);
    }
}

static SPOOL_ITEM_HASH_CACHE: LazyLock<Mutex<SpoolItemHashCache>> = LazyLock::new(Default::default);

pub(super) fn combine_mark_hash(head: Digest, item_hash: Digest) -> Digest {
    let mut pair = [0; 2 * size_of::<Digest>()];
    pair[..size_of::<Digest>()].copy_from_slice(&head);
    pair[size_of::<Digest>()..].copy_from_slice(&item_hash);
    crate::keyed_hash::digest_bytes(&pair)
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

/// The unexpanded item includes the digest of each referenced spool. Cache
/// both projections, including skipped shells and fc_ alias signatures, so a
/// hot prefix never reads disk even when it ends in a batch of tool calls.
fn spooled_hashes(
    writer: &mut io::BufWriter<Sink>,
    item: &Value,
    payload: Option<&crate::payload::Payload>,
) -> Option<SpoolHashes> {
    payload?;
    let bytes = crate::payload::ws_spool_bytes(item);
    if bytes == 0 {
        return None;
    }
    let mut sink = Sink::new();
    sink.hash.update(&(bytes as u64).to_le_bytes());
    crate::payload::write_json_sorted(&mut sink, item, None).expect("JSON item key");
    let key = sink.finish();
    if let Ok(mut cache) = SPOOL_ITEM_HASH_CACHE.lock()
        && let Some(hit) = cache.get(&key)
    {
        return Some(hit);
    }
    let (strict, bytes) = strict_hash(writer, item, payload);
    let projected = canonical::project(writer, item, payload, strict);
    let signature = match canonical::kind(item) {
        Some("function_call" | "custom_tool_call") => {
            canonical::call_signature(writer, item, payload)
        }
        _ => None,
    };
    let hashes = SpoolHashes {
        strict,
        bytes,
        projected,
        signature,
    };
    if let Ok(mut cache) = SPOOL_ITEM_HASH_CACHE.lock() {
        cache.insert(key, hashes);
    }
    Some(hashes)
}

fn strict_hash(
    writer: &mut io::BufWriter<Sink>,
    item: &Value,
    payload: Option<&crate::payload::Payload>,
) -> (Digest, usize) {
    let stripped = without_empty_logprobs(item);
    let (item, removed) = stripped.as_ref().map_or((item, 0), |(v, n)| (v, *n));
    let before_bytes = writer.get_ref().bytes;
    crate::payload::write_json_sorted(&mut *writer, item, payload).expect("JSON item");
    writer.flush().expect("digest item");
    let bytes = writer.get_ref().bytes - before_bytes + removed * r#","logprobs":[]"#.len();
    (writer.get_mut().finish(), bytes)
}

pub(super) fn hash_item_with_payload(
    writer: &mut io::BufWriter<Sink>,
    item: &Value,
    payload: Option<&crate::payload::Payload>,
) -> (Digest, usize) {
    if let Some(hit) = spooled_hashes(writer, item, payload) {
        return (hit.strict, hit.bytes);
    }
    strict_hash(writer, item, payload)
}

pub(super) fn measure_item(
    writer: &mut io::BufWriter<Sink>,
    item: &Value,
    payload: Option<&crate::payload::Payload>,
) -> (Digest, usize, Option<canonical::Item>) {
    if let Some(hit) = spooled_hashes(writer, item, payload) {
        return (hit.strict, hit.bytes, hit.projected);
    }
    let (strict, bytes) = strict_hash(writer, item, payload);
    (
        strict,
        bytes,
        canonical::project(writer, item, payload, strict),
    )
}

pub(super) fn issued_signature(
    writer: &mut io::BufWriter<Sink>,
    item: &Value,
    payload: Option<&crate::payload::Payload>,
) -> Option<Digest> {
    if let Some(hit) = spooled_hashes(writer, item, payload) {
        return hit.signature;
    }
    canonical::call_signature(writer, item, payload)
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
