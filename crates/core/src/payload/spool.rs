use super::{SPOOL_IO_CHUNK, acquire_spool_io_permit, spool_limit};
use crate::resources::{
    MIB,
    memory::{self, Charge, Kind},
};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, BufWriter, Read, Write};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, RwLock, Weak};

static SPOOL_BYTES: AtomicU64 = AtomicU64::new(0);
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static COLD: Mutex<BTreeMap<u64, Weak<RwLock<Backing>>>> = Mutex::new(BTreeMap::new());

fn temporary() -> io::Result<File> {
    let options = crate::runtime_settings::current();
    if options.payload_spool_dir.is_empty() {
        tempfile::tempfile()
    } else {
        tempfile::tempfile_in(&options.payload_spool_dir)
    }
}

static FILE_BYTES: AtomicU64 = AtomicU64::new(0);
static FILE_PEAK: AtomicU64 = AtomicU64::new(0);

struct DiskSpool {
    file: File,
    len: u64,
    origin: &'static str,
}

impl DiskSpool {
    fn create(origin: &'static str) -> io::Result<Self> {
        Ok(Self {
            file: temporary()?,
            len: 0,
            origin,
        })
    }
}

impl Write for DiskSpool {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.file.write(buf)?;
        let bytes = n as u64;
        self.len += bytes;
        let total = FILE_BYTES.fetch_add(bytes, Relaxed) + bytes;
        FILE_PEAK.fetch_max(total, Relaxed);
        metrics::counter!("monoize_payload_disk_written_bytes_total", "origin" => self.origin)
            .increment(bytes);
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl Drop for DiskSpool {
    fn drop(&mut self) {
        FILE_BYTES.fetch_sub(self.len, Relaxed);
    }
}

pub(crate) fn publish_disk_usage() {
    metrics::gauge!("monoize_payload_disk_bytes").set(FILE_BYTES.load(Relaxed) as f64);
    metrics::gauge!("monoize_payload_disk_peak_bytes").set(FILE_PEAK.load(Relaxed) as f64);
}

enum Backing {
    File(DiskSpool),
    Memory {
        data: Vec<u8>,
        charge: Charge,
        auto: bool,
    },
}

impl Backing {
    fn new() -> io::Result<Self> {
        let settings = crate::runtime_settings::current();
        let auto = settings.storage == "auto";
        if settings.storage == "tempdir" || (auto && memory::under_pressure()) {
            return DiskSpool::create("direct").map(Self::File);
        }
        let kind = if auto { Kind::Spool } else { Kind::Pinned };
        Ok(Self::Memory {
            data: Vec::new(),
            charge: Charge::new(kind),
            auto,
        })
    }

    fn append(&mut self, buf: &[u8], part_start: usize) -> io::Result<usize> {
        let (data, charge, auto) = match self {
            Self::File(file) => return file.write(buf),
            Self::Memory { data, charge, auto } => (data, charge, auto),
        };
        let size = data.len().saturating_add(buf.len());
        let part_bytes = size.saturating_sub(part_start);
        let growth = size.saturating_sub(data.capacity());
        if (*auto && part_bytes > crate::runtime_settings::current().payload_memory_threshold_bytes)
            || !charge.try_grow(growth)
        {
            if !*auto {
                return Err(io::Error::other("payload memory budget exhausted"));
            }
            let mut file = DiskSpool::create("overflow")?;
            file.write_all(data)?;
            *self = Self::File(file);
            metrics::counter!("monoize_payload_spills_total", "reason" => "write").increment(1);
            return self.append(buf, part_start);
        }
        data.try_reserve_exact(buf.len())
            .map_err(io::Error::other)?;
        data.extend_from_slice(buf);
        Ok(buf.len())
    }
}

/// A single immutable byte range. All readers share the same backing across a spill.
pub struct Spool {
    data: Arc<RwLock<Backing>>,
    registration: Option<u64>,
    pub(super) len: u64,
    pub(super) digest: [u8; 32],
}

impl Spool {
    pub fn len(&self) -> u64 {
        self.len
    }

    /// Whether the spool contains no bytes.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        match &*self.data.read().unwrap() {
            Backing::Memory { data, .. } => (&data[offset.min(self.len) as usize..]).read(buf),
            #[cfg(unix)]
            Backing::File(file) => std::os::unix::fs::FileExt::read_at(&file.file, buf, offset),
            #[cfg(windows)]
            Backing::File(file) => {
                std::os::windows::fs::FileExt::seek_read(&file.file, buf, offset)
            }
            #[cfg(not(any(unix, windows)))]
            Backing::File(file) => {
                use std::io::{Seek, SeekFrom};
                let mut file = file.file.try_clone()?;
                file.seek(SeekFrom::Start(offset))?;
                file.read(buf)
            }
        }
    }
}

impl Drop for Spool {
    fn drop(&mut self) {
        if let Some(id) = self.registration {
            COLD.lock().unwrap().remove(&id);
        }
        SPOOL_BYTES.fetch_sub(self.len, Relaxed);
    }
}

// Readers can continue using memory during disk I/O. Only the final swap is exclusive.
fn migrate(data: &RwLock<Backing>) -> io::Result<usize> {
    let mut file = DiskSpool::create("migration")?;
    let written = {
        let guard = data.read().unwrap();
        let Backing::Memory {
            data, auto: true, ..
        } = &*guard
        else {
            return Ok(0);
        };
        file.write_all(data)?;
        data.len()
    };
    *data.write().unwrap() = Backing::File(file);
    metrics::counter!("monoize_payload_spills_total", "reason" => "pressure").increment(1);
    Ok(written)
}

fn migrate_batch() -> io::Result<()> {
    let mut remaining = 8 * MIB;
    for _ in 0..64 {
        let Some((id, weak)) = COLD.lock().unwrap().pop_first() else {
            break;
        };
        let Some(data) = weak.upgrade() else { continue };
        match migrate(&data) {
            Ok(n) => remaining = remaining.saturating_sub(n),
            Err(error) => {
                let mut cold = COLD.lock().unwrap();
                if Arc::strong_count(&data) > 1 {
                    cold.insert(id, weak);
                }
                return Err(error);
            }
        }
        if remaining == 0 || !memory::under_pressure() {
            break;
        }
    }
    Ok(())
}

pub(crate) async fn spill_cold() {
    if COLD.lock().unwrap().is_empty() {
        return;
    }
    let permit = acquire_spool_io_permit().await;
    let result = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        migrate_batch()
    })
    .await;
    if let Err(error) = result.map_err(io::Error::other).and_then(|r| r) {
        tracing::warn!(%error, "could not migrate payload, retaining in memory");
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
}

struct OpenSpool {
    part_start: usize,
    digest: Option<ring::digest::Context>,
    spool: Spool,
}

pub(crate) struct SpoolWriter(BufWriter<OpenSpool>);

impl SpoolWriter {
    pub(crate) fn new() -> io::Result<Self> {
        Self::create(true)
    }

    pub(crate) fn output() -> io::Result<Self> {
        Self::create(false)
    }

    fn create(hash: bool) -> io::Result<Self> {
        Ok(Self(BufWriter::with_capacity(
            SPOOL_IO_CHUNK,
            OpenSpool {
                part_start: 0,
                digest: hash.then(|| ring::digest::Context::new(&ring::digest::SHA256)),
                spool: Spool {
                    data: Arc::new(RwLock::new(Backing::new()?)),
                    registration: None,
                    len: 0,
                    digest: [0; 32],
                },
            },
        )))
    }

    /// A JSON parser packs multiple resources together. A size threshold applies
    /// to one resource, while the memory charge covers the entire allocation.
    pub(super) fn begin_part(&mut self) -> io::Result<()> {
        let open = self.0.get_ref();
        let end = (open.spool.len as usize).saturating_add(self.0.buffer().len());
        if end.saturating_sub(open.part_start)
            > crate::runtime_settings::current().payload_memory_threshold_bytes
        {
            self.0.flush()?;
        }
        self.0.get_mut().part_start = end;
        Ok(())
    }

    pub(crate) fn finish(mut self) -> io::Result<Spool> {
        self.0.flush()?;
        let mut open = self
            .0
            .into_inner()
            .map_err(io::IntoInnerError::into_error)?;
        if let Some(digest) = open.digest {
            open.spool.digest.copy_from_slice(digest.finish().as_ref());
        }
        let spool = &mut open.spool;
        if matches!(
            *spool.data.read().unwrap(),
            Backing::Memory { auto: true, .. }
        ) {
            let id = NEXT_ID.fetch_add(1, Relaxed);
            COLD.lock().unwrap().insert(id, Arc::downgrade(&spool.data));
            spool.registration = Some(id);
        }
        Ok(open.spool)
    }
}

impl Write for SpoolWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl Write for OpenSpool {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let requested = buf.len() as u64;
        SPOOL_BYTES
            .try_update(Relaxed, Relaxed, |used| {
                used.checked_add(requested)
                    .filter(|total| *total <= spool_limit())
            })
            .map_err(|_| io::Error::other("payload spool quota exceeded"))?;
        let result = Arc::get_mut(&mut self.spool.data)
            .unwrap()
            .get_mut()
            .unwrap()
            .append(buf, self.part_start);
        let written = result.as_ref().copied().unwrap_or(0) as u64;
        if written > 0 {
            metrics::counter!("monoize_payload_spool_written_bytes_total").increment(written);
        }
        if let Some(digest) = &mut self.digest {
            digest.update(&buf[..written as usize]);
        }
        self.spool.len += written;
        SPOOL_BYTES.fetch_sub(requested - written, Relaxed);
        result
    }

    fn flush(&mut self) -> io::Result<()> {
        match Arc::get_mut(&mut self.spool.data)
            .unwrap()
            .get_mut()
            .unwrap()
        {
            Backing::File(file) => file.flush(),
            Backing::Memory { .. } => Ok(()),
        }
    }
}
