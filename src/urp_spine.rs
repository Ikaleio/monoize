use crate::payload::Snapshot;
use crate::upstream_websocket::{save_ws_snapshot, save_ws_snapshot_raw};
use serde_json::Value;
use std::io;
use std::sync::Arc;

const CHUNK: usize = 64 * 1024;
const BLOCK: usize = 64;

pub(crate) fn is_envelope_reasoning_item(item: &Value) -> bool {
    item.get("type").and_then(Value::as_str) == Some("reasoning")
        && (item
            .get("id")
            .and_then(Value::as_str)
            .is_some_and(|id| id.starts_with("rs_gemini_"))
            || item
                .get("encrypted_content")
                .and_then(Value::as_str)
                .is_some_and(|s| {
                    s.starts_with("mz1.") || s.starts_with(crate::urp::REASONING_ENVELOPE_PREFIX)
                }))
}

/// Keep the item boundaries while serializing, so terminal output can be
/// measured and then appended without parsing or encoding it a second time.
#[derive(Default)]
pub(crate) struct EncodedItems {
    bytes: Vec<u8>,
    ends: Vec<usize>,
    has_envelope_reasoning: bool,
}

impl EncodedItems {
    pub(crate) fn new(items: &[Value]) -> Self {
        let mut bytes = Vec::with_capacity(128);
        let mut ends = Vec::with_capacity(items.len());
        let mut has_envelope_reasoning = false;
        bytes.push(b'[');
        for item in items {
            if !ends.is_empty() {
                bytes.push(b',');
            }
            if !has_envelope_reasoning && is_envelope_reasoning_item(item) {
                has_envelope_reasoning = true;
            }
            serde_json::to_writer(&mut bytes, item).expect("JSON item");
            ends.push(bytes.len());
        }
        bytes.push(b']');
        Self {
            bytes,
            ends,
            has_envelope_reasoning,
        }
    }

    pub(crate) fn has_envelope_reasoning(&self) -> bool {
        self.has_envelope_reasoning
    }

    pub(crate) fn count(&self) -> usize {
        self.ends.len()
    }

    pub(crate) fn len(&self) -> usize {
        self.bytes.len().max(2)
    }
}

/// Only the last, unsealed array is ever rewritten. Forks share both the
/// immutable blocks and the partial block until it gains another chunk.
#[derive(Clone, Default)]
pub(crate) struct ChunkedSpine {
    superblocks: Vec<Arc<[(Snapshot, usize); BLOCK]>>,
    current_block: Arc<Vec<(Snapshot, usize)>>,
    tail: Option<(Snapshot, usize)>,
}

impl ChunkedSpine {
    pub(crate) fn append(&mut self, items: EncodedItems) -> io::Result<()> {
        let EncodedItems { bytes, ends, .. } = items;
        if ends.is_empty() {
            return Ok(());
        }
        if self.tail.is_none() && (ends.len() == 1 || bytes.len() <= CHUNK) {
            return self.store(bytes, ends.len());
        }
        let (mut chunk, mut count) = match self.tail.take() {
            Some((tail, prior_count)) => {
                let mut chunk = tail.read_bytes()?.into_owned();
                chunk.pop();
                chunk.push(b',');
                (chunk, prior_count)
            }
            None => (vec![b'['], 0),
        };
        let mut start = 1;
        let mut start_idx = 0;
        for (idx, &end) in ends.iter().enumerate() {
            if chunk.len() + (end - start) + 1 < CHUNK && end != bytes.len() - 1 {
                continue;
            }
            chunk.extend_from_slice(&bytes[start..end]);
            chunk.push(b']');
            count += idx + 1 - start_idx;
            self.store(chunk, count)?;
            if end == bytes.len() - 1 {
                break;
            }
            chunk = vec![b'['];
            count = 0;
            start = end + 1;
            start_idx = idx + 1;
        }
        Ok(())
    }

    fn store(&mut self, chunk: Vec<u8>, count: usize) -> io::Result<()> {
        if chunk.len() >= CHUNK {
            self.seal(save_ws_snapshot(chunk)?, count);
        } else {
            let snap = if chunk.len() < 4096 {
                save_ws_snapshot_raw(chunk)?
            } else {
                save_ws_snapshot(chunk)?
            };
            self.tail = Some((snap, count));
        }
        Ok(())
    }

    pub(crate) fn seal(&mut self, snapshot: Snapshot, count: usize) {
        let block = Arc::make_mut(&mut self.current_block);
        block.push((snapshot, count));
        if block.len() == BLOCK {
            let array = std::mem::take(block)
                .try_into()
                .unwrap_or_else(|_| unreachable!());
            self.superblocks.push(Arc::new(array));
        }
    }

    pub(crate) fn unique_snapshots(&self) -> impl Iterator<Item = &Snapshot> {
        self.chunks().map(|(snap, _)| snap)
    }

    fn chunks(&self) -> impl Iterator<Item = &(Snapshot, usize)> {
        self.superblocks
            .iter()
            .flat_map(|block| block.iter())
            .chain(self.current_block.iter())
            .chain(&self.tail)
    }

    /// Loads only the items starting at `skip_items`, touching zero sealed
    /// chunks whose cumulative item range precedes `skip_items`.
    pub(crate) async fn load_from(&self, mut skip_items: usize) -> io::Result<Vec<Value>> {
        let mut out = Vec::new();
        for (snap, count) in self.chunks() {
            if skip_items >= *count {
                skip_items -= *count;
                continue;
            }
            let mut items: Vec<Value> = snap.load().await?;
            if skip_items > 0 {
                out.extend(items.drain(skip_items..));
                skip_items = 0;
            } else {
                out.extend(items);
            }
        }
        Ok(out)
    }

    pub(crate) fn own_resident_bytes(&self) -> usize {
        self.superblocks.capacity() * size_of::<Arc<[(Snapshot, usize); BLOCK]>>()
    }

    pub(crate) fn shared_blocks(&self) -> impl Iterator<Item = (usize, usize)> {
        self.superblocks
            .iter()
            .map(|block| {
                (
                    Arc::as_ptr(block) as usize,
                    size_of::<[(Snapshot, usize); BLOCK]>(),
                )
            })
            .chain(std::iter::once((
                Arc::as_ptr(&self.current_block) as usize,
                size_of::<Vec<(Snapshot, usize)>>()
                    + self.current_block.capacity() * size_of::<(Snapshot, usize)>(),
            )))
    }
}
