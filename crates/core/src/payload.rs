//! Wire strings over the JSON threshold travel as references. Only markers
//! registered in the current request can resolve to a spool.

use serde_json::Value;
use std::collections::HashMap;
use std::io::{self, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

mod base64;
mod json;
mod parts;
mod snapshot;
mod spool;
pub(crate) mod sse;
mod stream;

pub(crate) use base64::{base64_stream, validate_base64_bytes};
pub(crate) use json::{
    JsonInput, JsonKind, ReadError, escapes_marker, may_hold_marker, read_json, read_packed,
    read_value, spool_strings, write_json, write_json_sorted,
};
pub use json::{contains_prefix, data_url_header_len, write_escaped, write_spooled};
pub(crate) use parts::{SharedLedger, push_merged};
pub(crate) use snapshot::Snapshot;
pub use spool::Spool;
pub(crate) use spool::{SpoolWriter, publish_disk_usage, spill_cold};
pub(crate) use stream::{
    JsonBody, body_failure, file_stream, http_limit, ingress_busy, json_response, json_stream,
    large_route, read_utf8_chunks,
};
pub use stream::{literal, rewrite_large, spool_utf8};

pub(crate) const CHUNK: usize = 65_536;
pub const SPOOL_IO_CHUNK: usize = 256 * 1024;
pub(crate) const WIRE_LIMIT: usize = if usize::BITS >= 64 {
    (10u64 * 1024 * 1024 * 1024) as usize
} else {
    usize::MAX
};
/// A marker is this prefix, an id of [`ID_LEN`] hex digits and a final `~`.
pub const PREFIX: &str = "~monoize-spool:";
pub const ID_LEN: usize = 64;
const MIN_MARKER_LEN: usize = PREFIX.len() + ID_LEN + 1;

tokio::task_local! {
    static PAYLOAD: Arc<Payload>;
}

#[derive(Default)]
pub struct Payload {
    has_spools: AtomicBool,
    strings: Mutex<HashMap<String, SpoolText>>,
}

pub fn current() -> Option<Arc<Payload>> {
    PAYLOAD.try_with(Arc::clone).ok()
}

pub(crate) fn scoped<T, F>(payload: Arc<Payload>, work: F) -> impl Future<Output = T>
where
    F: Future<Output = T>,
{
    PAYLOAD.scope(payload, work)
}

pub(crate) fn sync_scoped<T>(payload: Arc<Payload>, work: impl FnOnce() -> T) -> T {
    PAYLOAD.sync_scope(payload, work)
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

/// Like [`tokio::task::spawn_blocking`], for work that reads the large texts of this request.
pub(crate) fn spawn_blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> tokio::task::JoinHandle<T> {
    match current() {
        Some(payload) => tokio::task::spawn_blocking(move || PAYLOAD.sync_scope(payload, work)),
        None => tokio::task::spawn_blocking(work),
    }
}

pub(super) fn spool_limit() -> u64 {
    crate::runtime_settings::current().payload_spool_max_bytes as u64
}

#[derive(Clone, Copy)]
pub(super) struct SpoolRange {
    pub(super) start: u64,
    pub(super) len: u64,
    pub(super) needs_escape: bool,
    pub(super) valid_base64: Option<bool>,
    /// How many items the text has when it is a JSON list, which stands without quotes.
    pub(super) items: Option<usize>,
}

impl Payload {
    pub(crate) fn is_empty(&self) -> bool {
        !self.has_spools.load(Ordering::Acquire)
    }

    pub(crate) fn insert(&self, spool: Spool) -> String {
        let marker = text_marker(&spool.digest);
        let len = spool.len;
        let mut strings = self.strings.lock().unwrap();
        strings.entry(marker.clone()).or_insert_with(|| SpoolText {
            spool: Arc::new(spool),
            start: 0,
            len,
            needs_escape: true,
            valid_base64: None,
            items: None,
        });
        self.has_spools.store(true, Ordering::Release);
        marker
    }

    pub(super) fn insert_spool_ranges(&self, spool: Spool, ranges: HashMap<String, SpoolRange>) {
        if ranges.is_empty() {
            return;
        }
        let spool = Arc::new(spool);
        let mut strings = self.strings.lock().unwrap();
        for (marker, range) in ranges {
            strings.entry(marker).or_insert_with(|| SpoolText {
                spool: spool.clone(),
                start: range.start,
                len: range.len,
                needs_escape: range.needs_escape,
                valid_base64: range.valid_base64,
                items: range.items,
            });
        }
        self.has_spools.store(true, Ordering::Release);
    }

    /// Share spools without holding both registries' locks simultaneously.
    pub(crate) fn inherit(&self, from: &Payload) {
        if std::ptr::eq(self, from) || from.is_empty() {
            return;
        }
        let entries: Vec<(String, SpoolText)> = {
            let guard = from.strings.lock().unwrap();
            guard.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
        };
        if entries.is_empty() {
            return;
        }
        let mut strings = self.strings.lock().unwrap();
        for (marker, source) in entries {
            strings.entry(marker).or_insert(source);
        }
        self.has_spools.store(true, Ordering::Release);
    }

    /// Approximate marker registry footprint, excluding spool bodies.
    pub(crate) fn metadata_resident_bytes(&self) -> usize {
        if self.is_empty() {
            return 0;
        }
        let strings = self.strings.lock().unwrap();
        let table = strings
            .capacity()
            .saturating_mul(size_of::<(String, SpoolText)>() + 1);
        let keys: usize = strings.keys().map(String::capacity).sum();
        table.saturating_add(keys)
    }

    /// Like `inherit`, but only for markers referenced by `value`.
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
        for (marker, source) in entries {
            strings.entry(marker).or_insert(source);
        }
        self.has_spools.store(true, Ordering::Release);
    }

    /// The large texts that `value` refers to, by the id in their markers. They stay readable for as
    /// long as the caller keeps them, also after the request.
    pub fn referenced(&self, value: &Value) -> Vec<(String, SpoolText)> {
        if self.is_empty() {
            return Vec::new();
        }
        let mut found = HashMap::new();
        collect_referenced_spools(value, &self.strings.lock().unwrap(), &mut found);
        let id = |marker: String| marker[PREFIX.len()..PREFIX.len() + ID_LEN].to_owned();
        found
            .into_iter()
            .map(|(marker, text)| (id(marker), text))
            .collect()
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
                return Some(Part::Spool(spool));
            }
            Some(Part::Inline(std::mem::take(&mut text)))
        })
    }

    /// The JSON list that `text` stands for.
    pub(super) fn list(&self, text: &str) -> Option<SpoolText> {
        self.lookup_exact(text)
            .filter(|source| source.items.is_some())
    }

    pub(crate) fn lookup_exact(&self, marker: &str) -> Option<SpoolText> {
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
    source: &HashMap<String, SpoolText>,
    out: &mut HashMap<String, SpoolText>,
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
                    && let Some(source) = source.get(&text[start..end])
                {
                    let marker = &text[start..end];
                    if !out.contains_key(marker) {
                        out.insert(marker.to_owned(), source.clone());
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

pub(crate) fn text_marker(digest: &[u8]) -> String {
    format!("{PREFIX}{}~", hex::encode(digest))
}

#[derive(Clone)]
pub struct SpoolText {
    spool: Arc<Spool>,
    start: u64,
    len: u64,
    needs_escape: bool,
    valid_base64: Option<bool>,
    items: Option<usize>,
}

impl SpoolText {
    /// Shares an aligned range of a validated Base64 string without reading the payload. The
    /// range gets its own identity and keeps its own reference to the underlying spool.
    pub(crate) fn base64_view(&self, range: std::ops::Range<usize>) -> Option<String> {
        if self.valid_base64 != Some(true)
            || !range.start.is_multiple_of(4)
            || !range.end.is_multiple_of(4)
            || range.end as u64 > self.len
        {
            return None;
        }
        let len = range.end.checked_sub(range.start)? as u64;
        if len == 0 {
            return Some(String::new());
        }
        let start = self.start + range.start as u64;
        let mut digest = ring::digest::Context::new(&ring::digest::SHA256);
        digest.update(b"base64 view");
        digest.update(&self.spool.digest);
        digest.update(&start.to_be_bytes());
        digest.update(&len.to_be_bytes());
        let marker = text_marker(digest.finish().as_ref());
        let scope = current()?;
        let mut strings = scope.strings.lock().unwrap();
        strings.entry(marker.clone()).or_insert_with(|| SpoolText {
            start,
            len,
            needs_escape: false,
            ..self.clone()
        });
        Some(marker)
    }

    /// Whether this range contains no bytes.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Byte length of this range, without reading the spool.
    pub fn len(&self) -> u64 {
        self.len
    }

    pub(super) fn needs_escape(&self) -> bool {
        self.needs_escape
    }

    /// Whether it stands for a JSON list instead of a string.
    pub fn is_list(&self) -> bool {
        self.items.is_some()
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
    Spool(SpoolText),
}

/// Reuse base64 validation performed while spooling incoming JSON.
pub(crate) fn is_validated_base64(text: &str) -> Option<bool> {
    let payload = current()?;
    payload.lookup_exact(text)?.valid_base64
}

/// The number of items when `text` stands for a list that [`JsonKind::Vectors`] left in the spool.
pub(crate) fn list_len(text: &str) -> Option<usize> {
    current()?.list(text)?.items
}

pub fn has_large_text(text: &str) -> bool {
    let Some(payload) = current() else {
        return false;
    };
    if payload.is_empty() || !text.contains(PREFIX) {
        return false;
    }
    payload
        .parts(text)
        .any(|part| matches!(part, Part::Spool(_)))
}

pub fn text_len(text: &str) -> usize {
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
            Part::Spool(spool) => spool.len() as usize,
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
                    .any(|part| matches!(part, Part::Spool(_)))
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
/// spooled `~monoize-spool:...~` references, without reading spool contents.
/// Counts repeated references every time they appear.
pub(crate) fn expanded_json_len(value: &Value) -> usize {
    fn visit(value: &Value, payload: &Payload) -> usize {
        match value {
            Value::String(text) => {
                if let Some(list) = payload.list(text) {
                    return list.len() as usize;
                }
                let mut total = 2usize; // surrounding quotes
                if text.len() >= MIN_MARKER_LEN
                    && memchr::memmem::find(text.as_bytes(), PREFIX.as_bytes()).is_some()
                {
                    for part in payload.parts(text) {
                        match part {
                            Part::Inline(inline) => {
                                total = total.saturating_add(crate::upstream::escaped_len(inline));
                            }
                            Part::Spool(source) => {
                                total = total.saturating_add(source.len() as usize);
                            }
                        }
                    }
                    total
                } else {
                    crate::upstream::escaped_len(text).saturating_add(2)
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
                        .saturating_add(crate::upstream::escaped_len(key).saturating_add(2))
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
                    Part::Spool(text) => text.len() as usize,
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

pub fn text_reader(text: &str) -> io::Result<Box<dyn Read + Send + '_>> {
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
                Some(Part::Spool(spool)) => Some(Box::new(spool.reader_at(0)?)),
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
