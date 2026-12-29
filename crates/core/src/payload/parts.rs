//! Append-only histories stored as shared JSON-array parts.

use super::Snapshot;
use std::collections::HashMap;
use std::io;

/// Concatenates two compact JSON arrays without parsing their elements.
fn concat_arrays(left: &[u8], right: &[u8]) -> Vec<u8> {
    if left.len() <= 2 {
        return right.to_vec();
    }
    if right.len() <= 2 {
        return left.to_vec();
    }
    let mut out = Vec::with_capacity(left.len() + right.len() - 1);
    out.extend_from_slice(&left[..left.len() - 1]);
    out.push(b',');
    out.extend_from_slice(&right[1..]);
    out
}

/// Appends `part` and merges tail parts while the newest is at least as large
/// as its predecessor. Part sizes then strictly decrease toward the tail, so a
/// history keeps O(log n) parts and every byte is rewritten O(log n) times.
/// Merged parts are new allocations: holders of the old parts keep sharing
/// them, which is what lets forks and older entries share a prefix.
pub(crate) fn push_merged(
    parts: &mut Vec<Snapshot>,
    part: Snapshot,
    save: impl Fn(Vec<u8>) -> io::Result<Snapshot>,
) -> io::Result<()> {
    parts.push(part);
    while let [.., prev, last] = parts.as_slice()
        && last.len() >= prev.len()
    {
        let merged = save(concat_arrays(&prev.read_bytes()?, &last.read_bytes()?))?;
        parts.truncate(parts.len() - 2);
        parts.push(merged);
    }
    Ok(())
}

/// Resident bytes of shared allocations, each counted once however many
/// holders reference it. Keys are allocation addresses (`Snapshot::ptr_id`).
#[derive(Default)]
pub(crate) struct SharedLedger {
    refs: HashMap<usize, (usize, usize)>,
    total: usize,
}

impl SharedLedger {
    pub(crate) fn total(&self) -> usize {
        self.total
    }

    pub(crate) fn ref_count(&self, ptr: usize) -> usize {
        self.refs.get(&ptr).map_or(0, |&(count, _)| count)
    }

    pub(crate) fn add(&mut self, ptr: usize, bytes: usize) {
        let slot = self.refs.entry(ptr).or_insert((0, bytes));
        if slot.0 == 0 {
            self.total = self.total.saturating_add(slot.1);
        }
        slot.0 += 1;
    }

    pub(crate) fn remove(&mut self, ptr: usize) {
        if let Some(slot) = self.refs.get_mut(&ptr) {
            slot.0 = slot.0.saturating_sub(1);
            if slot.0 == 0 {
                self.total = self.total.saturating_sub(slot.1);
                self.refs.remove(&ptr);
            }
        }
    }
}
