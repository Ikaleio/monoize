//! Request-scoped storage for wire strings that exceed the in-memory JSON threshold.
//!
//! Protocol codecs still use strings and serde_json values. They can move and
//! concatenate file references without loading the bytes. Only a reference
//! registered in the current request can resolve to a file.

use serde_json::Value;
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufWriter, Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

mod base64;
mod json;
mod parts;
mod snapshot;
pub(crate) mod sse;
mod stream;

pub(crate) use base64::{base64_stream, validate_base64_bytes};
pub(crate) use json::{JsonInput, ReadError, read_json, write_json, write_json_sorted};
pub(crate) use parts::{SharedLedger, push_merged};
pub(crate) use snapshot::Snapshot;
pub(crate) use stream::{
    JsonBody, file_stream, http_limit, json_response, json_stream, large_route, read_utf8_chunks,
    spool_utf8,
};

pub(crate) const CHUNK: usize = 65_536;
pub(crate) const SPOOL_IO_CHUNK: usize = 256 * 1024;
pub(crate) const WIRE_LIMIT: usize = if usize::BITS >= 64 {
    (10u64 * 1024 * 1024 * 1024) as usize
} else {
    usize::MAX
};
const PREFIX: &str = "~monoize-spool:";
const ID_LEN: usize = 64;
const MIN_MARKER_LEN: usize = PREFIX.len() + ID_LEN + 1;

tokio::task_local! {
    static PAYLOAD: Arc<Payload>;
}

#[derive(Default)]
pub(crate) struct Payload {
    has_spools: AtomicBool,
    strings: Mutex<HashMap<String, DiskText>>,
}

pub(crate) fn current() -> Option<Arc<Payload>> {
    PAYLOAD.try_with(Arc::clone).ok()
}

pub(crate) fn scoped<T, F>(payload: Arc<Payload>, work: F) -> impl Future<Output = T>
where
    F: Future<Output = T>,
{
    PAYLOAD.scope(payload, work)
}

pub(crate) fn spawn<F>(work: F) -> tokio::task::JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    match current() {
        Some(payload) => tokio::spawn(PAYLOAD.scope(payload, work)),
        None => tokio::spawn(work),
    }
}

static SPOOL_BYTES: AtomicU64 = AtomicU64::new(0);

pub(super) fn spool_limit() -> u64 {
    crate::runtime_settings::current().payload_spool_max_bytes as u64
}

pub(crate) struct Spool {
    file: File,
    len: u64,
    digest: [u8; 32],
}

impl Spool {
    pub(crate) fn len(&self) -> u64 {
        self.len
    }

    pub(crate) fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::FileExt;
            self.file.read_at(buf, offset)
        }
        #[cfg(not(unix))]
        {
            use std::io::{Seek, SeekFrom};
            let mut file = self.file.try_clone()?;
            file.seek(SeekFrom::Start(offset))?;
            file.read(buf)
        }
    }
}

impl Drop for Spool {
    fn drop(&mut self) {
        SPOOL_BYTES.fetch_sub(self.len, Ordering::Relaxed);
    }
}

struct OpenSpool {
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
        let settings = crate::runtime_settings::current();
        let file = if settings.payload_spool_dir.is_empty() {
            tempfile::tempfile()?
        } else {
            tempfile::tempfile_in(&settings.payload_spool_dir)?
        };
        Ok(Self(BufWriter::with_capacity(
            SPOOL_IO_CHUNK,
            OpenSpool {
                digest: hash.then(|| ring::digest::Context::new(&ring::digest::SHA256)),
                spool: Spool {
                    file,
                    len: 0,
                    digest: [0; 32],
                },
            },
        )))
    }

    pub(crate) fn finish(mut self) -> io::Result<Spool> {
        self.0.flush()?;
        self.0
            .into_inner()
            .map(|mut open| {
                if let Some(digest) = open.digest {
                    open.spool.digest.copy_from_slice(digest.finish().as_ref());
                }
                open.spool
            })
            .map_err(|error| error.into_error())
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
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
                used.checked_add(requested)
                    .filter(|total| *total <= spool_limit())
            })
            .map_err(|_| io::Error::other("payload spool quota exceeded"))?;
        let result = (&self.spool.file).write(buf);
        let written = result.as_ref().copied().unwrap_or(0) as u64;
        if written > 0 {
            metrics::counter!("monoize_payload_spool_written_bytes_total").increment(written);
        }
        if let Some(digest) = &mut self.digest {
            digest.update(&buf[..written as usize]);
        }
        self.spool.len += written;
        SPOOL_BYTES.fetch_sub(requested - written, Ordering::Relaxed);
        result
    }

    fn flush(&mut self) -> io::Result<()> {
        (&self.spool.file).flush()
    }
}

#[derive(Clone, Copy)]
pub(super) struct DiskRange {
    pub(super) start: u64,
    pub(super) len: u64,
    pub(super) needs_escape: bool,
    pub(super) valid_base64: Option<bool>,
}

impl Payload {
    pub(crate) fn is_empty(&self) -> bool {
        !self.has_spools.load(Ordering::Acquire)
    }

    pub(crate) fn insert(&self, spool: Spool) -> String {
        let marker = text_marker(&spool.digest);
        let len = spool.len;
        let mut strings = self.strings.lock().unwrap();
        strings.entry(marker.clone()).or_insert_with(|| DiskText {
            spool: Arc::new(spool),
            start: 0,
            len,
            needs_escape: true,
            valid_base64: None,
        });
        self.has_spools.store(true, Ordering::Release);
        marker
    }

    pub(super) fn insert_disk_ranges(&self, spool: Spool, ranges: HashMap<String, DiskRange>) {
        if ranges.is_empty() {
            return;
        }
        let spool = Arc::new(spool);
        let mut strings = self.strings.lock().unwrap();
        for (marker, range) in ranges {
            strings.entry(marker).or_insert_with(|| DiskText {
                spool: spool.clone(),
                start: range.start,
                len: range.len,
                needs_escape: range.needs_escape,
                valid_base64: range.valid_base64,
            });
        }
        self.has_spools.store(true, Ordering::Release);
    }

    /// Merges spooled text handles from `from` into `self` without copying the
    /// underlying spool files. Safe against self-inheritance and lock-order
    /// inversion.
    pub(crate) fn inherit(&self, from: &Payload) {
        if std::ptr::eq(self, from) || from.is_empty() {
            return;
        }
        let entries: Vec<(String, DiskText)> = {
            let guard = from.strings.lock().unwrap();
            guard.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
        };
        if entries.is_empty() {
            return;
        }
        let mut strings = self.strings.lock().unwrap();
        for (marker, disk) in entries {
            strings.entry(marker).or_insert(disk);
        }
        self.has_spools.store(true, Ordering::Release);
    }

    /// Approximate in-memory footprint of the marker registry (excluding
    /// disk-spooled file bodies). Returns 0 when no spools are registered.
    pub(crate) fn metadata_resident_bytes(&self) -> usize {
        if self.is_empty() {
            return 0;
        }
        let strings = self.strings.lock().unwrap();
        let table = strings
            .capacity()
            .saturating_mul(size_of::<(String, DiskText)>() + 1);
        let keys: usize = strings.keys().map(String::capacity).sum();
        table.saturating_add(keys)
    }

    /// Merges only disk spools referenced anywhere inside `value` from `from`
    /// into `self` without copying underlying spool files. Safe against
    /// self-inheritance and lock-order inversion.
    pub(crate) fn inherit_referenced(&self, from: &Payload, value: &Value) {
        if std::ptr::eq(self, from) || from.is_empty() {
            return;
        }
        let entries = {
            let guard = from.strings.lock().unwrap();
            let mut found = HashMap::new();
            collect_referenced_spools(value, &guard, &mut found);
            found
        };
        if entries.is_empty() {
            return;
        }
        let mut strings = self.strings.lock().unwrap();
        for (marker, disk) in entries {
            strings.entry(marker).or_insert(disk);
        }
        self.has_spools.store(true, Ordering::Release);
    }

    pub(crate) fn parts<'a, 'b>(&'b self, mut text: &'a str) -> impl Iterator<Item = Part<'a>> + 'b
    where
        'a: 'b,
    {
        let empty = self.is_empty();
        std::iter::from_fn(move || {
            if text.is_empty() {
                return None;
            }
            if empty {
                return Some(Part::Inline(std::mem::take(&mut text)));
            }
            let mut candidates = text.match_indices(PREFIX);
            for (offset, _) in &mut candidates {
                let end = offset + PREFIX.len() + ID_LEN + 1;
                let Some(marker) = text.get(offset..end) else {
                    continue;
                };
                if !marker.ends_with('~') {
                    continue;
                }
                let Some(spool) = self.strings.lock().unwrap().get(marker).cloned() else {
                    continue;
                };
                if offset > 0 {
                    let (prefix, rest) = text.split_at(offset);
                    text = rest;
                    return Some(Part::Inline(prefix));
                }
                text = &text[end..];
                return Some(Part::Disk(spool));
            }
            Some(Part::Inline(std::mem::take(&mut text)))
        })
    }

    fn lookup_exact(&self, marker: &str) -> Option<DiskText> {
        if self.is_empty()
            || marker.len() != PREFIX.len() + ID_LEN + 1
            || !marker.starts_with(PREFIX)
            || !marker.ends_with('~')
        {
            return None;
        }
        self.strings.lock().unwrap().get(marker).cloned()
    }
}

fn collect_referenced_spools(
    value: &Value,
    source: &HashMap<String, DiskText>,
    out: &mut HashMap<String, DiskText>,
) {
    match value {
        Value::String(text) if text.len() >= MIN_MARKER_LEN => {
            let bytes = text.as_bytes();
            let prefix = PREFIX.as_bytes();
            let mut offset = 0usize;
            while let Some(rel) = memchr::memmem::find(&bytes[offset..], prefix) {
                let start = offset + rel;
                let end = start + MIN_MARKER_LEN;
                if end > bytes.len() {
                    break;
                }
                if bytes[end - 1] == b'~'
                    && let Some(disk) = source.get(&text[start..end])
                {
                    let marker = &text[start..end];
                    if !out.contains_key(marker) {
                        out.insert(marker.to_owned(), disk.clone());
                    }
                    offset = end;
                    continue;
                }
                offset = start + prefix.len();
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_referenced_spools(item, source, out);
            }
        }
        Value::Object(fields) => {
            for val in fields.values() {
                collect_referenced_spools(val, source, out);
            }
        }
        _ => {}
    }
}

fn text_marker(digest: &[u8]) -> String {
    format!("{PREFIX}{}~", hex::encode(digest))
}

#[derive(Clone)]
pub(crate) struct DiskText {
    spool: Arc<Spool>,
    start: u64,
    len: u64,
    needs_escape: bool,
    valid_base64: Option<bool>,
}

impl DiskText {
    pub(crate) fn len(&self) -> u64 {
        self.len
    }

    pub(super) fn needs_escape(&self) -> bool {
        self.needs_escape
    }

    pub(super) fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let offset = offset.min(self.len);
        let remaining = (self.len - offset) as usize;
        let to_read = buf.len().min(remaining);
        if to_read == 0 {
            return Ok(0);
        }
        self.spool.read_at(self.start + offset, &mut buf[..to_read])
    }

    pub(crate) fn reader_at(&self, offset: u64) -> io::Result<SpoolReader> {
        let offset = offset.min(self.len);
        Ok(SpoolReader {
            spool: self.spool.clone(),
            pos: self.start + offset,
            end: self.start + self.len,
        })
    }
}

pub(crate) struct SpoolReader {
    spool: Arc<Spool>,
    pos: u64,
    end: u64,
}

impl Read for SpoolReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let remaining = (self.end - self.pos) as usize;
        let to_read = out.len().min(remaining);
        if to_read == 0 {
            return Ok(0);
        }
        let n = self.spool.read_at(self.pos, &mut out[..to_read])?;
        self.pos += n as u64;
        Ok(n)
    }
}

pub(crate) enum Part<'a> {
    Inline(&'a str),
    Disk(DiskText),
}

/// O(1) check for spooled base64 blobs whose validity was already verified while
/// streaming the incoming JSON payload to disk.
pub(crate) fn is_validated_base64(text: &str) -> Option<bool> {
    let payload = current()?;
    payload.lookup_exact(text)?.valid_base64
}

pub(crate) fn has_large_text(text: &str) -> bool {
    let Some(payload) = current() else {
        return false;
    };
    if payload.is_empty() || !text.contains(PREFIX) {
        return false;
    }
    payload
        .parts(text)
        .any(|part| matches!(part, Part::Disk(_)))
}

pub(crate) fn text_len(text: &str) -> usize {
    let Some(payload) = current() else {
        return text.len();
    };
    if payload.is_empty() || !text.contains(PREFIX) {
        return text.len();
    }
    payload
        .parts(text)
        .map(|part| match part {
            Part::Inline(text) => text.len(),
            Part::Disk(spool) => spool.len() as usize,
        })
        .sum()
}

pub(crate) fn text_equal(left: &str, right: &str) -> Result<bool, String> {
    if left == right {
        return Ok(true);
    }
    if !(has_large_text(left) || has_large_text(right)) || text_len(left) != text_len(right) {
        return Ok(false);
    }
    let compare = || -> io::Result<bool> {
        let mut left = io::BufReader::with_capacity(CHUNK, text_reader(left)?);
        let mut right = io::BufReader::with_capacity(CHUNK, text_reader(right)?);
        use io::BufRead;
        loop {
            let a = left.fill_buf()?;
            let b = right.fill_buf()?;
            let n = a.len().min(b.len());
            if n == 0 {
                return Ok(a.is_empty() && b.is_empty());
            }
            if a[..n] != b[..n] {
                return Ok(false);
            }
            left.consume(n);
            right.consume(n);
        }
    };
    compare().map_err(|error| format!("read payload spool: {error}"))
}

pub(crate) fn redact_large(value: &mut Value) -> usize {
    fn visit(value: &mut Value, payload: Option<&Payload>) -> usize {
        match value {
            Value::String(text) => {
                if let Some(payload) = payload
                    && text.contains(PREFIX)
                {
                    let mut has_disk = false;
                    let mut total = 0usize;
                    for part in payload.parts(text) {
                        match part {
                            Part::Inline(inline) => total = total.saturating_add(inline.len()),
                            Part::Disk(disk) => {
                                has_disk = true;
                                total = total.saturating_add(disk.len() as usize);
                            }
                        }
                    }
                    if has_disk {
                        *value = serde_json::json!({"omitted_bytes":total,"truncated":true});
                        return total;
                    }
                }
                // Bodies under the fast-path JSON threshold stay inline without
                // DiskText spools; still redact >CHUNK blobs in captures.
                if text.len() > CHUNK {
                    let total = text.len();
                    *value = serde_json::json!({"omitted_bytes":total,"truncated":true});
                    return total;
                }
                0
            }
            Value::Array(items) => items.iter_mut().map(|v| visit(v, payload)).sum(),
            Value::Object(fields) => fields.values_mut().map(|v| visit(v, payload)).sum(),
            _ => 0,
        }
    }
    let payload = current().filter(|payload| !payload.is_empty());
    visit(value, payload.as_deref())
}

/// Returns `true` iff `bytes` contains a complete internal spool marker
/// (`~monoize-spool:<64 lowercase hex chars>~`), matching `Payload`'s exact
/// marker grammar so prose mentioning the prefix does not match.
pub(crate) fn contains_spool_marker_bytes(bytes: &[u8]) -> bool {
    let prefix = PREFIX.as_bytes();
    if bytes.len() < MIN_MARKER_LEN {
        return false;
    }
    let mut offset = 0usize;
    while let Some(rel) = memchr::memmem::find(&bytes[offset..], prefix) {
        let start = offset + rel;
        let end = start + MIN_MARKER_LEN;
        if end > bytes.len() {
            return false;
        }
        if bytes[end - 1] == b'~'
            && bytes[start + prefix.len()..end - 1]
                .iter()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return true;
        }
        offset = start + prefix.len();
    }
    false
}

/// Returns `true` iff `s` contains a complete internal spool marker.
pub(crate) fn is_spool_marker_str(s: &str) -> bool {
    contains_spool_marker_bytes(s.as_bytes())
}

/// Returns `true` iff any string anywhere in `value` contains a complete
/// internal spool marker.
pub(crate) fn contains_spool_marker(value: &Value) -> bool {
    match value {
        Value::String(text) => is_spool_marker_str(text),
        Value::Array(items) => items.iter().any(contains_spool_marker),
        Value::Object(fields) => fields.values().any(contains_spool_marker),
        _ => false,
    }
}

pub(crate) fn contains_large(value: &Value) -> bool {
    fn visit(value: &Value, payload: &Payload) -> bool {
        match value {
            Value::String(text)
                if text.len() >= MIN_MARKER_LEN
                    && memchr::memmem::find(text.as_bytes(), PREFIX.as_bytes()).is_some() =>
            {
                payload
                    .parts(text)
                    .any(|part| matches!(part, Part::Disk(_)))
            }
            Value::Array(items) => items.iter().any(|v| visit(v, payload)),
            Value::Object(fields) => fields.values().any(|v| visit(v, payload)),
            _ => false,
        }
    }
    let Some(payload) = current().filter(|payload| !payload.is_empty()) else {
        return false;
    };
    visit(value, &payload)
}

/// Counts the exact compact JSON byte length of `value` after expanding all
/// spooled `~monoize-spool:...~` references, without reading disk spools.
/// Counts repeated references every time they appear.
pub(crate) fn expanded_json_len(value: &Value) -> usize {
    fn visit(value: &Value, payload: &Payload) -> usize {
        match value {
            Value::String(text) => {
                let mut total = 2usize; // surrounding quotes
                if text.len() >= MIN_MARKER_LEN
                    && memchr::memmem::find(text.as_bytes(), PREFIX.as_bytes()).is_some()
                {
                    for part in payload.parts(text) {
                        match part {
                            Part::Inline(inline) => {
                                total = total.saturating_add(
                                    crate::upstream::counted_json_len(inline)
                                        .unwrap_or(inline.len() + 2)
                                        .saturating_sub(2),
                                );
                            }
                            Part::Disk(disk) => {
                                total = total.saturating_add(disk.len() as usize);
                            }
                        }
                    }
                    total
                } else {
                    crate::upstream::counted_json_len(text).unwrap_or(text.len() + 2)
                }
            }
            Value::Array(items) => {
                let mut total = 2usize;
                for (index, item) in items.iter().enumerate() {
                    if index != 0 {
                        total = total.saturating_add(1);
                    }
                    total = total.saturating_add(visit(item, payload));
                }
                total
            }
            Value::Object(fields) => {
                let mut total = 2usize;
                for (index, (key, val)) in fields.iter().enumerate() {
                    if index != 0 {
                        total = total.saturating_add(1);
                    }
                    total = total
                        .saturating_add(
                            crate::upstream::counted_json_len(key).unwrap_or(key.len() + 2),
                        )
                        .saturating_add(1)
                        .saturating_add(visit(val, payload));
                }
                total
            }
            _ => crate::upstream::serialized_json_len(value),
        }
    }
    match current().filter(|payload| !payload.is_empty()) {
        Some(payload) => visit(value, &payload),
        None => crate::upstream::serialized_json_len(value),
    }
}

/// A WS write buffers one frame. Bound the additional materialization, counting
/// repeated references each time. The markers already contain a SHA-256 digest.
pub(crate) fn ws_spool_bytes(value: &Value) -> usize {
    fn count(value: &Value, payload: &Payload) -> usize {
        match value {
            Value::String(text) if text.contains(PREFIX) => payload
                .parts(text)
                .map(|part| match part {
                    Part::Inline(_) => 0,
                    Part::Disk(text) => text.len() as usize,
                })
                .fold(0, usize::saturating_add),
            Value::Array(items) => items
                .iter()
                .map(|v| count(v, payload))
                .fold(0, usize::saturating_add),
            Value::Object(items) => items
                .values()
                .map(|v| count(v, payload))
                .fold(0, usize::saturating_add),
            _ => 0,
        }
    }
    current()
        .filter(|payload| !payload.is_empty())
        .map_or(0, |payload| count(value, &payload))
}

pub(crate) fn text_reader(text: &str) -> io::Result<Box<dyn Read + Send + '_>> {
    let Some(payload) = current().filter(|payload| !payload.is_empty()) else {
        return Ok(Box::new(text.as_bytes()));
    };
    if !text.contains(PREFIX) {
        return Ok(Box::new(text.as_bytes()));
    }
    Ok(Box::new(TextReader {
        parts: payload.parts(text).collect::<Vec<_>>().into_iter(),
        active: None,
    }))
}

struct TextReader<'a> {
    parts: std::vec::IntoIter<Part<'a>>,
    active: Option<Box<dyn Read + Send + 'a>>,
}

impl Read for TextReader<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        loop {
            if let Some(active) = &mut self.active {
                let n = active.read(out)?;
                if n != 0 {
                    return Ok(n);
                }
            }
            self.active = match self.parts.next() {
                Some(Part::Inline(text)) => Some(Box::new(text.as_bytes())),
                Some(Part::Disk(spool)) => Some(Box::new(spool.reader_at(0)?)),
                None => return Ok(0),
            };
        }
    }
}

const MAX_CONCURRENT_SPOOL_IO: usize = 12;

static SPOOL_IO_SEMAPHORE: std::sync::LazyLock<Arc<tokio::sync::Semaphore>> =
    std::sync::LazyLock::new(|| Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_SPOOL_IO)));

pub(super) async fn acquire_spool_io_permit() -> tokio::sync::OwnedSemaphorePermit {
    SPOOL_IO_SEMAPHORE
        .clone()
        .acquire_owned()
        .await
        .expect("spool IO semaphore is never closed")
}
