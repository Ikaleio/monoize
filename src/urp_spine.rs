//! A long Responses conversation in pieces that its turns share.

pub(crate) mod bookmark;
pub(crate) mod cache;

use crate::payload::Snapshot;
use crate::upstream_websocket::{save_ws_snapshot, save_ws_snapshot_raw};
use crate::urp::{
    Request, Transcript,
    codec::{Malformed, responses},
};
use serde_json::Value;
use std::io;
use std::ops::Range;
use std::sync::Arc;

const CHUNK: usize = 64 * 1024;
const BLOCK: usize = 64;

/// What a turn added to a conversation. Its nodes name their messages by the numbers that these had
/// in the last request, because the next one can then share the nodes as they are.
#[derive(Clone)]
pub(crate) struct Part {
    first_message: u32,
    added: Transcript,
}

impl Part {
    /// Reads the items that follow the part `before`.
    pub(crate) fn read(items: Vec<Value>, before: Option<&Self>) -> Self {
        let first_message = before.map_or(0, |part| {
            part.first_message + part.added.messages.len() as u32
        });
        let mut added = responses::read_items(items);
        added.shift_messages(0, first_message);
        Self {
            first_message,
            added,
        }
    }

    /// The memory of everything but the texts.
    pub(crate) fn head_bytes(&self) -> usize {
        // Measured on conversations of agents. Most of it are the layouts of the native objects.
        const NODE: usize = 1536;
        self.added.nodes.len() * NODE
    }
}

/// Decodes a request whose `input` lacks the items in front, which are `known` already.
pub(crate) fn decode_after<'a>(
    known: impl IntoIterator<Item = &'a mut Arc<Part>>,
    body: Value,
) -> Result<Request, Malformed> {
    let mut request = responses::decode_request(body)?;
    let input = &mut request.input;
    let rest = input.split_off(input.instructions());
    for part in known {
        let first = input.messages.len() as u32;
        if part.first_message != first {
            let part = Arc::make_mut(part);
            part.added.shift_messages(part.first_message, first);
            part.first_message = first;
        }
        input.messages.extend_from_slice(&part.added.messages);
        input.nodes.extend_from_slice(&part.added.nodes);
    }
    input.append(rest);
    Ok(request)
}

/// Keep the item boundaries while serializing, so terminal output can be
/// measured and then appended without parsing or encoding it a second time.
#[derive(Default)]
pub(crate) struct EncodedItems {
    bytes: Vec<u8>,
    ends: Vec<usize>,
}

impl EncodedItems {
    pub(crate) fn new(items: &[Value]) -> Self {
        let mut bytes = Vec::with_capacity(128);
        let mut ends = Vec::with_capacity(items.len());
        bytes.push(b'[');
        for item in items {
            if !ends.is_empty() {
                bytes.push(b',');
            }
            crate::payload::write_json(&mut bytes, item, None).expect("JSON item");
            ends.push(bytes.len());
        }
        bytes.push(b']');
        Self { bytes, ends }
    }

    /// The items at these `places` of a JSON text.
    pub(crate) fn of_text(text: &str, places: &[Range<usize>]) -> Self {
        let len = places.iter().map(|place| place.len() + 1).sum::<usize>();
        let mut bytes = Vec::with_capacity(len + 1);
        let mut ends = Vec::with_capacity(places.len());
        bytes.push(b'[');
        for place in places {
            if !ends.is_empty() {
                bytes.push(b',');
            }
            bytes.extend_from_slice(&text.as_bytes()[place.clone()]);
            ends.push(bytes.len());
        }
        bytes.push(b']');
        Self { bytes, ends }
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
        let EncodedItems { bytes, ends } = items;
        if ends.is_empty() {
            return Ok(());
        }
        if self.tail.is_none() && (ends.len() == 1 || bytes.len() <= CHUNK) {
            return self.store(bytes, ends.len());
        }
        let (mut chunk, mut count) = match self.tail.take() {
            Some((tail, prior_count)) => {
                let mut chunk = tail.read_bytes()?.to_vec();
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
