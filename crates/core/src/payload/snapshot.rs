use crate::resources::memory::{Charge, Kind};
use bytes::Bytes;
use std::borrow::Cow;
use std::io;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

// Snapshots are immutable compact JSON stored strictly in memory (never per-snapshot
// temp files/FDs). Payloads >= 4 KiB are zstd-compressed (level 1) when compression
// saves >= 25%, slashing long-lived history RAM.
const SNAPSHOT_ZSTD_THRESHOLD: usize = 4096;
/// A turn waits for its snapshots before it goes to the upstream. From this size on, one is stored
/// as it is and compressed in the background.
const PACK_LATER: usize = 16 * 1024;

struct BudgetCharge {
    used: &'static AtomicUsize,
    amount: usize,
}

impl BudgetCharge {
    fn reserve(used: &'static AtomicUsize, amount: usize, budget: usize) -> Option<Self> {
        used.try_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
            current.checked_add(amount).filter(|total| *total <= budget)
        })
        .ok()?;
        Some(Self { used, amount })
    }

    fn shrink_to(&mut self, amount: usize) {
        if let Some(excess) = self.amount.checked_sub(amount) {
            self.amount = amount;
            self.used.fetch_sub(excess, Ordering::Relaxed);
        }
    }
}

impl Drop for BudgetCharge {
    fn drop(&mut self) {
        self.used.fetch_sub(self.amount, Ordering::Relaxed);
    }
}

#[derive(Clone)]
pub(crate) struct Snapshot(Arc<SnapshotData>);

struct SnapshotData {
    raw_len: usize,
    stored: Mutex<Stored>,
}

struct Stored {
    bytes: Bytes,
    compressed: bool,
    memory: Option<BudgetCharge>,
    resident: Charge,
}

impl SnapshotData {
    fn pack(&self) {
        let bytes = self.stored.lock().unwrap().bytes.clone();
        let (packed, _, compressed) = pack_snapshot_bytes(Cow::Borrowed(&bytes));
        let size = stored_size(&packed);
        let mut stored = self.stored.lock().unwrap();
        stored.bytes = packed.into();
        stored.compressed = compressed;
        if let Some(memory) = &mut stored.memory {
            memory.shrink_to(size);
        }
        stored.resident.shrink_to(size);
    }
}

fn stored_size(bytes: &[u8]) -> usize {
    bytes.len().saturating_add(size_of::<SnapshotData>())
}

fn pack_snapshot_bytes(bytes: Cow<'_, [u8]>) -> (Box<[u8]>, usize, bool) {
    let raw_len = bytes.len();
    if raw_len >= SNAPSHOT_ZSTD_THRESHOLD {
        // Reuse the encoder workspace, but never retain a transcript buffer on a worker.
        thread_local! {
            static PACKER: std::cell::RefCell<Option<zstd::bulk::Compressor<'static>>> =
                std::cell::RefCell::new(zstd::bulk::Compressor::new(1).ok());
        }
        let packed = PACKER.with_borrow_mut(|packer| packer.as_mut()?.compress(&bytes).ok());
        if let Some(compressed) = packed
            && compressed.len().saturating_mul(4) < raw_len.saturating_mul(3)
        {
            return (compressed.into_boxed_slice(), raw_len, true);
        }
    }
    (bytes.into_owned().into_boxed_slice(), raw_len, false)
}

impl Snapshot {
    #[cfg(test)]
    pub(crate) fn in_memory(bytes: Vec<u8>) -> Self {
        Self::cached(bytes).unwrap()
    }

    pub(crate) fn cached<'a>(bytes: impl Into<Cow<'a, [u8]>>) -> io::Result<Self> {
        let (stored, raw_len, compressed) = pack_snapshot_bytes(bytes.into());
        let size = stored_size(&stored);
        Ok(Self(Arc::new(SnapshotData {
            raw_len,
            stored: Mutex::new(Stored {
                resident: Self::charge(size)?,
                bytes: stored.into(),
                compressed,
                memory: None,
            }),
        })))
    }

    fn charge(bytes: usize) -> io::Result<Charge> {
        Charge::reserve(Kind::Cache, bytes)
            .ok_or_else(|| io::Error::other("node snapshot memory budget exhausted"))
    }

    /// Stores bytes in memory bounded by the caller-supplied atomic usage counter
    /// and byte budget.
    pub(crate) fn with_budget(
        bytes: Vec<u8>,
        compress: bool,
        used: &'static AtomicUsize,
        budget: usize,
    ) -> io::Result<Self> {
        let raw_len = bytes.len();
        let store = |bytes: Bytes, compressed| {
            let size = stored_size(&bytes);
            let memory = BudgetCharge::reserve(used, size, budget)
                .ok_or_else(|| io::Error::other("snapshot memory budget exhausted"))?;
            Ok(Self(Arc::new(SnapshotData {
                raw_len,
                stored: Mutex::new(Stored {
                    bytes,
                    compressed,
                    memory: Some(memory),
                    resident: Self::charge(size)?,
                }),
            })))
        };
        if !compress || raw_len < SNAPSHOT_ZSTD_THRESHOLD {
            return store(bytes.into_boxed_slice().into(), false);
        }
        let bytes = Bytes::from(bytes);
        if raw_len >= PACK_LATER
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
            && let Ok(snapshot) = store(bytes.clone(), false)
        {
            let data = Arc::downgrade(&snapshot.0);
            runtime.spawn_blocking(move || data.upgrade().map(|data| data.pack()));
            return Ok(snapshot);
        }
        let (packed, _, compressed) = pack_snapshot_bytes(Cow::Borrowed(&bytes));
        store(packed.into(), compressed)
    }

    fn stored(&self) -> MutexGuard<'_, Stored> {
        self.0.stored.lock().unwrap()
    }

    pub(crate) fn read_bytes(&self) -> io::Result<Bytes> {
        let (bytes, compressed) = {
            let stored = self.stored();
            (stored.bytes.clone(), stored.compressed)
        };
        if !compressed {
            return Ok(bytes);
        }
        let raw = zstd::bulk::decompress(&bytes, self.0.raw_len).map_err(io::Error::other)?;
        Ok(raw.into())
    }

    pub(crate) fn len(&self) -> usize {
        self.0.raw_len
    }

    pub(crate) fn stored_bytes(&self) -> usize {
        stored_size(&self.stored().bytes)
    }

    pub(crate) fn ptr_id(&self) -> usize {
        Arc::as_ptr(&self.0) as usize
    }

    pub(crate) async fn load<T: serde::de::DeserializeOwned + Send + 'static>(
        &self,
    ) -> io::Result<T> {
        let bytes = self.read_bytes()?;
        serde_json::from_slice(&bytes).map_err(io::Error::other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn snapshot_compresses_compressible_payloads_and_tracks_budget() {
        static USED: AtomicUsize = AtomicUsize::new(0);
        let raw = vec![b'a'; 16_384];
        let snap = Snapshot::with_budget(raw.clone(), true, &USED, 4096).expect("within budget");
        assert_eq!(snap.len(), 16_384);
        assert!(snap.stored_bytes() < 4096);
        assert_eq!(snap.read_bytes().unwrap().as_ref(), raw.as_slice());
        assert_eq!(USED.load(Ordering::Relaxed), snap.stored_bytes());
        assert_eq!(snap.ptr_id(), snap.clone().ptr_id());

        let err = Snapshot::with_budget(vec![b'b'; 256], false, &USED, snap.stored_bytes());
        assert!(err.is_err());
        drop(snap);
        assert_eq!(USED.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn spool_marker_detectors_match_exact_grammar() {
        let marker = format!("~monoize-spool:{}~", "0123456789abcdef".repeat(4));
        assert!(crate::payload::is_spool_marker_str(&marker));
        assert!(crate::payload::is_spool_marker_str(&format!(
            "prefix-{marker}-suffix"
        )));
        assert!(crate::payload::contains_spool_marker(&json!({
            "nested": [{"text": marker}]
        })));
        // Prose mentioning the prefix, uppercase hex, or truncated digest must not match.
        assert!(!crate::payload::is_spool_marker_str("~monoize-spool:prose"));
        assert!(!crate::payload::is_spool_marker_str(&format!(
            "~monoize-spool:{}~",
            "A".repeat(64)
        )));
        assert!(!crate::payload::is_spool_marker_str(&format!(
            "~monoize-spool:{}~",
            "a".repeat(63)
        )));
        assert!(!crate::payload::contains_spool_marker(&json!({
            "text": "~monoize-spool:not-a-marker~"
        })));
    }

    #[test]
    fn payload_inherit_referenced_copies_only_referenced_markers() {
        use std::io::Write;
        let from = crate::payload::Payload::default();
        assert_eq!(from.metadata_resident_bytes(), 0);
        let mut w1 = crate::payload::SpoolWriter::new().unwrap();
        w1.write_all(b"keep-spool-data").unwrap();
        let kept = from.insert(w1.finish().unwrap());
        let mut w2 = crate::payload::SpoolWriter::new().unwrap();
        w2.write_all(b"drop-spool-data").unwrap();
        let dropped = from.insert(w2.finish().unwrap());
        assert!(from.metadata_resident_bytes() > 0);

        let dst = crate::payload::Payload::default();
        dst.inherit_referenced(
            &from,
            &json!({"input": [{"content": format!("prefix-{kept}-suffix")}]}),
        );
        assert!(dst.metadata_resident_bytes() > 0);
        assert!(
            dst.parts(&kept)
                .any(|p| matches!(p, crate::payload::Part::Spool(_)))
        );
        assert!(
            !dst.parts(&dropped)
                .any(|p| matches!(p, crate::payload::Part::Spool(_)))
        );
    }
}
