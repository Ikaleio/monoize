use super::ReadError;
use super::write::{next_json_escape_pos, write_escaped};
use crate::payload::base64::{StreamingBase64Validator, validate_base64_bytes};
use crate::payload::{CHUNK, PREFIX, Payload, SpoolRange, SpoolWriter, text_marker};
use serde::de::IgnoredAny;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{self, Write};
use std::sync::Arc;

/// What a body holds, which decides how much of it may stay in memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum JsonKind {
    Request,
    Response,
    /// JSON text inside of a request, such as a tool result. The request already fit into memory with
    /// it. Nothing gets packed, because a codec needs the contents.
    Nested,
    /// Embeddings. Their long lists stay text in the spool, because a parsed number takes about ten
    /// times as much memory.
    Vectors,
}

impl JsonKind {
    /// The most bytes outside of text, and of everything that no file holds.
    const fn limits(self) -> (usize, usize) {
        const MIB: usize = 1024 * 1024;
        match self {
            Self::Request | Self::Nested => (16 * MIB, 64 * MIB),
            Self::Response | Self::Vectors => (4 * MIB, 4 * MIB),
        }
    }
}

const REQUEST_INLINE_TEXT_BUDGET: usize = 16 * 1024 * 1024;
const MIN_PACKED_TEXT: usize = 1024;

/// A request with hundreds of images needs at most one shared temporary file.
#[derive(Default)]
struct SharedSpool {
    writer: Option<SpoolWriter>,
    ranges: HashMap<String, SpoolRange>,
    end: u64,
}

impl SharedSpool {
    fn ensure_writer(&mut self) -> io::Result<&mut SpoolWriter> {
        if self.writer.is_none() {
            self.writer = Some(SpoolWriter::output()?);
        }
        Ok(self.writer.as_mut().expect("writer just initialized"))
    }

    fn write_bytes(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.ensure_writer()?.write_all(bytes)?;
        self.end += bytes.len() as u64;
        Ok(())
    }

    /// `items` is present for a list, see [`SpoolRange::items`].
    fn store_whole(
        &mut self,
        text: &[u8],
        needs_escape: bool,
        items: Option<usize>,
    ) -> io::Result<String> {
        let digest = ring::digest::digest(&ring::digest::SHA256, text);
        let marker = text_marker(digest.as_ref());
        if !self.ranges.contains_key(&marker) {
            self.ensure_writer()?.begin_part()?;
            let start = self.end;
            self.write_bytes(text)?;
            let valid_base64 = Some(validate_base64_bytes(text));
            self.ranges.insert(
                marker.clone(),
                SpoolRange {
                    start,
                    len: text.len() as u64,
                    needs_escape,
                    valid_base64,
                    items,
                },
            );
        }
        Ok(marker)
    }

    fn register(self, payload: &Payload) -> io::Result<()> {
        if let Some(writer) = self.writer {
            payload.insert_spool_ranges(writer.finish()?, self.ranges);
        }
        Ok(())
    }
}

/// Moves the long strings of parsed `values` to the spool, as [`JsonInput`] does while it reads, and
/// those that look like a marker. `values` hold no real marker. Returns whether any string moved.
pub(crate) fn spool_strings(values: &mut [Value], payload: &Payload) -> io::Result<bool> {
    fn visit(value: &mut Value, spool: &mut SharedSpool) -> io::Result<()> {
        match value {
            Value::String(text) if text.len() > CHUNK || text.contains(PREFIX) => {
                let header = data_url_header_len(&text.as_bytes()[..text.len().min(CHUNK)]);
                let (header, data) = text.split_at(header);
                let needs_escape = next_json_escape_pos(data.as_bytes()).is_some();
                let marker = spool.store_whole(data.as_bytes(), needs_escape, None)?;
                *text = format!("{header}{marker}");
                Ok(())
            }
            Value::Array(items) => items.iter_mut().try_for_each(|item| visit(item, spool)),
            Value::Object(fields) => fields.values_mut().try_for_each(|item| visit(item, spool)),
            _ => Ok(()),
        }
    }
    let mut spool = SharedSpool::default();
    values
        .iter_mut()
        .try_for_each(|value| visit(value, &mut spool))?;
    let has_any = spool.writer.is_some();
    spool.register(payload)?;
    Ok(has_any)
}

pub(crate) struct JsonInput {
    payload: Arc<Payload>,
    kind: JsonKind,
    compact: Vec<u8>,
    structure_remaining: usize,
    request_text: Option<RequestText>,
    shared_spool: SharedSpool,
    string: Option<JsonString>,
    // Object member names are the only quoted tokens followed by a colon.
    pending_string: Option<JsonString>,
    /// The innermost open list of [`JsonKind::Vectors`], as long as it holds no string.
    list: Vec<u8>,
}

impl JsonInput {
    pub(crate) fn new(payload: Arc<Payload>) -> Self {
        Self::of(JsonKind::Response, payload)
    }

    pub(crate) fn of(kind: JsonKind, payload: Arc<Payload>) -> Self {
        Self {
            payload,
            kind,
            compact: Vec::new(),
            structure_remaining: kind.limits().0,
            request_text: (kind == JsonKind::Request).then(RequestText::default),
            shared_spool: SharedSpool::default(),
            string: None,
            pending_string: None,
            list: Vec::new(),
        }
    }

    pub(crate) fn push(&mut self, bytes: &[u8]) -> Result<(), ReadError> {
        self.consume(bytes, false)
    }

    /// WebSocket text frames have already passed UTF-8 validation.
    pub(crate) fn push_str(&mut self, text: &str) -> Result<(), ReadError> {
        self.consume(text.as_bytes(), true)
    }

    fn consume(&mut self, mut bytes: &[u8], utf8: bool) -> Result<(), ReadError> {
        while !bytes.is_empty() {
            if let Some(string) = &mut self.string {
                let consumed = string.push(bytes, &mut self.shared_spool)?;
                bytes = &bytes[consumed..];
                if string.closed {
                    self.pending_string = self.string.take();
                }
                continue;
            }
            if let Some(string) = self.pending_string.take() {
                let offset = bytes
                    .iter()
                    .position(|b| !matches!(b, b' ' | b'\n' | b'\r' | b'\t'));
                let Some(offset) = offset else {
                    self.pending_string = Some(string);
                    break;
                };
                bytes = &bytes[offset..];
                self.append_string(string, bytes[0] == b':')?;
            }
            let next = memchr::memchr(b'"', bytes).unwrap_or(bytes.len());
            match self.kind {
                JsonKind::Vectors => self.append_lists(&bytes[..next])?,
                _ => self.append(&bytes[..next], next)?,
            }
            if let Some(request_text) = &mut self.request_text {
                request_text.scan(&bytes[..next])?;
            }
            if next == bytes.len() {
                break;
            }
            self.keep_list()?;
            if matches!(self.kind, JsonKind::Response | JsonKind::Nested)
                && let Some(len) = self.copy_string(&bytes[next..], utf8)?
            {
                bytes = &bytes[next + len..];
                continue;
            }
            self.string = Some(JsonString::default());
            bytes = &bytes[next + 1..];
        }
        Ok(())
    }

    /// A complete unescaped string can go straight to the compact JSON or the spool.
    /// Leave split tokens, uncertain keys and escaped markers to the streaming decoder.
    fn copy_string(&mut self, quoted: &[u8], utf8: bool) -> Result<Option<usize>, ReadError> {
        let Some(end) = memchr::memchr2(b'"', b'\\', &quoted[1..]).map(|i| i + 1) else {
            return Ok(None);
        };
        if quoted[end] != b'"' {
            return Ok(None);
        }
        let key = match quoted.get(end + 1) {
            Some(b':') => true,
            Some(b',' | b'}' | b']') => false,
            _ => return Ok(None),
        };
        let text = &quoted[1..end];
        if text.len() <= CHUNK {
            if !key && super::contains_prefix(text) {
                return Ok(None);
            }
            // The final JSON parse still checks UTF-8 and control characters.
            self.append(&quoted[..=end], if key { end + 1 } else { 2 })?;
        } else {
            if key
                || (!utf8 && std::str::from_utf8(text).is_err())
                || text.iter().copied().min().is_some_and(|b| b < 0x20)
            {
                return Ok(None);
            }
            let header = data_url_header_len(&text[..CHUNK]);
            let marker = self
                .shared_spool
                .store_whole(&text[header..], false, None)?;
            self.append(&quoted[..=header], 1)?;
            self.append(marker.as_bytes(), 0)?;
            self.append(b"\"", 1)?;
        }
        Ok(Some(end + 1))
    }

    /// Like [`append`](Self::append), but moves the long lists to the spool.
    fn append_lists(&mut self, mut bytes: &[u8]) -> Result<(), ReadError> {
        while !bytes.is_empty() {
            let bracket = memchr::memchr2(b'[', b']', bytes);
            let (inner, rest) = bytes.split_at(bracket.unwrap_or(bytes.len()));
            if self.list.is_empty() {
                self.append(inner, inner.len())?;
            } else {
                // Gemini puts every number on an indented line of its own.
                for word in inner.split(u8::is_ascii_whitespace) {
                    self.list.extend_from_slice(word);
                }
                let limit = self.kind.limits().0;
                if self.list.len() > limit {
                    return Err(ReadError::JsonLimit {
                        component: "JSON list",
                        limit,
                    });
                }
            }
            let Some((bracket, rest)) = rest.split_first() else {
                break;
            };
            if *bracket == b'[' {
                self.keep_list()?;
                self.list.push(b'[');
            } else if self.list.is_empty() {
                self.append(b"]", 1)?;
            } else {
                self.list.push(b']');
                self.store_list()?;
            }
            bytes = rest;
        }
        Ok(())
    }

    /// Leaves a reference in place of the complete list. A short or a broken one stays.
    fn store_list(&mut self) -> Result<(), ReadError> {
        if self.list.len() < MIN_PACKED_TEXT {
            return self.keep_list();
        }
        let Ok(items) = serde_json::from_slice::<Vec<IgnoredAny>>(&self.list) else {
            return self.keep_list();
        };
        let marker = self
            .shared_spool
            .store_whole(&self.list, false, Some(items.len()))?;
        self.list.clear();
        self.append(format!("\"{marker}\"").as_bytes(), 2)
    }

    fn keep_list(&mut self) -> Result<(), ReadError> {
        let list = std::mem::take(&mut self.list);
        self.append(&list, list.len())
    }

    fn append(&mut self, bytes: &[u8], structure_len: usize) -> Result<(), ReadError> {
        self.reserve_compact(bytes.len(), structure_len)?;
        self.compact.extend_from_slice(bytes);
        Ok(())
    }

    fn reserve_compact(&mut self, added_len: usize, structure_len: usize) -> Result<(), ReadError> {
        let (structure_limit, compact_limit) = self.kind.limits();
        self.structure_remaining =
            self.structure_remaining
                .checked_sub(structure_len)
                .ok_or(ReadError::JsonLimit {
                    component: "JSON structure",
                    limit: structure_limit,
                })?;
        if self.compact.len().saturating_add(added_len) > compact_limit {
            return Err(ReadError::JsonLimit {
                component: "In-memory JSON",
                limit: compact_limit,
            });
        }
        Ok(())
    }

    fn append_string(&mut self, string: JsonString, key: bool) -> Result<(), ReadError> {
        let needs_escape = string.needs_escape;
        let is_spooled = string.spooled.is_some();
        let text = string.finish(&mut self.shared_spool, key)?;

        if let Some(request_text) = &mut self.request_text {
            if key {
                request_text.key(&text);
            } else if !is_spooled
                && !text.contains(PREFIX)
                && let Some(packed) =
                    request_text.maybe_pack(&text, needs_escape, &mut self.shared_spool)?
            {
                let start = self.compact.len();
                self.compact.push(b'"');
                write_escaped(&mut self.compact, packed.as_bytes())
                    .expect("writing to Vec cannot fail");
                self.compact.push(b'"');
                let written = self.compact.len() - start;
                self.check_compact_after_write(written, 2)?;
                return Ok(());
            }
        }

        let start = self.compact.len();
        self.compact.push(b'"');
        if !needs_escape && !is_spooled {
            self.compact.extend_from_slice(text.as_bytes());
        } else if !needs_escape && is_spooled {
            // `prefix` (if any) and the hex marker are already escape-free when `!needs_escape`.
            self.compact.extend_from_slice(text.as_bytes());
        } else {
            write_escaped(&mut self.compact, text.as_bytes()).expect("writing to Vec cannot fail");
        }
        self.compact.push(b'"');
        let written = self.compact.len() - start;
        if let Some(request_text) = &mut self.request_text
            && !key
        {
            request_text.inline_bytes = request_text.inline_bytes.saturating_add(written - 2);
        }
        // Value text has its own budget; its two quotes still contribute to the structure.
        let structure_len = if key { written } else { 2 };
        self.check_compact_after_write(written, structure_len)
    }

    fn check_compact_after_write(
        &mut self,
        _written: usize,
        structure_len: usize,
    ) -> Result<(), ReadError> {
        let (structure_limit, compact_limit) = self.kind.limits();
        self.structure_remaining =
            self.structure_remaining
                .checked_sub(structure_len)
                .ok_or(ReadError::JsonLimit {
                    component: "JSON structure",
                    limit: structure_limit,
                })?;
        if self.compact.len() > compact_limit {
            return Err(ReadError::JsonLimit {
                component: "In-memory JSON",
                limit: compact_limit,
            });
        }
        Ok(())
    }

    pub(crate) fn finish(mut self) -> Result<Value, ReadError> {
        if self.string.is_some() {
            return Err(ReadError::IncompleteString);
        }
        if let Some(string) = self.pending_string.take() {
            self.append_string(string, false)?;
        }
        self.keep_list()?;
        self.shared_spool.register(&self.payload)?;
        let value = serde_json::from_slice(&self.compact)?;
        Ok(value)
    }
}

#[derive(Default)]
struct RequestText {
    inline_bytes: usize,
    containers: Vec<Container>,
}

// Only protocol text and media positions accept packed references. Another codec
// can parse a tool argument as nested JSON and needs its contents inline.
#[derive(Clone, Copy)]
enum Position {
    Root,
    History,
    Item,
    Content,
    Part,
    Text,
    MediaContainer,
    Other,
}

enum Container {
    Object {
        position: Position,
        member: Position,
    },
    Array(Position),
}

impl RequestText {
    fn position(&self) -> Position {
        match self.containers.last() {
            Some(Container::Object { member, .. }) | Some(Container::Array(member)) => *member,
            None => Position::Root,
        }
    }

    fn key(&mut self, key: &str) {
        use Position::*;
        if let Some(Container::Object { position, member }) = self.containers.last_mut() {
            *member = match (*position, key) {
                (Root, "input" | "messages" | "contents") => History,
                (Root, "instructions" | "system" | "prompt" | "systemInstruction") => Content,
                (Item | Part, "content" | "output" | "summary" | "parts") => Content,
                (Item | Part, "text" | "thinking") => Text,
                (Item | Part, "image_url" | "source" | "inlineData" | "inline_data") => {
                    MediaContainer
                }
                (MediaContainer, "url" | "data") => Text,
                _ => Other,
            };
        }
    }

    fn scan(&mut self, bytes: &[u8]) -> Result<(), ReadError> {
        use Position::*;
        for byte in bytes {
            let container = match byte {
                b'{' => Container::Object {
                    position: self.position(),
                    member: Other,
                },
                b'[' => Container::Array(match self.position() {
                    History => Item,
                    Content => Part,
                    _ => Other,
                }),
                b'}' | b']' => {
                    self.containers.pop();
                    continue;
                }
                _ => continue,
            };
            if self.containers.len() == 127 {
                return Err(ReadError::Invalid("recursion limit exceeded".into()));
            }
            self.containers.push(container);
        }
        Ok(())
    }

    fn maybe_pack(
        &mut self,
        text: &str,
        needs_escape: bool,
        spool: &mut SharedSpool,
    ) -> Result<Option<String>, ReadError> {
        let new_inline_bytes = self.inline_bytes.saturating_add(text.len());
        let spillable = matches!(
            self.position(),
            Position::History
                | Position::Item
                | Position::Content
                | Position::Part
                | Position::Text
                | Position::MediaContainer
        );
        if spillable
            && new_inline_bytes > REQUEST_INLINE_TEXT_BUDGET
            && text.len() >= MIN_PACKED_TEXT
        {
            let prefix_len = data_url_header_len(text.as_bytes());
            if text.len() - prefix_len >= MIN_PACKED_TEXT {
                let marker =
                    spool.store_whole(&text.as_bytes()[prefix_len..], needs_escape, None)?;
                let mut packed = String::with_capacity(prefix_len + marker.len());
                packed.push_str(&text[..prefix_len]);
                packed.push_str(&marker);
                self.inline_bytes = self.inline_bytes.saturating_add(prefix_len);
                return Ok(Some(packed));
            }
        }
        Ok(None)
    }
}

/// The length of `data:<type>;base64,` at the start of a text, or 0. The header stays in memory, so
/// one that looks like it holds a marker does not count.
pub fn data_url_header_len(bytes: &[u8]) -> usize {
    if !bytes.starts_with(b"data:") {
        return 0;
    }
    memchr::memchr(b',', bytes)
        .filter(|&end| bytes[..end].ends_with(b";base64"))
        .filter(|&end| !super::contains_prefix(&bytes[..end]))
        .and_then(|end| std::str::from_utf8(&bytes[..=end]).ok())
        .map_or(0, str::len)
}

struct SpooledStringState {
    start: u64,
    len: u64,
    digest: ring::digest::Context,
    b64: StreamingBase64Validator,
    needs_escape: bool,
}

#[derive(Default)]
struct JsonString {
    inline: Vec<u8>,
    spooled: Option<SpooledStringState>,
    prefix: String,
    utf8_tail: Vec<u8>,
    escape: Vec<u8>,
    needs_escape: bool,
    closed: bool,
}

impl JsonString {
    fn push(&mut self, bytes: &[u8], spool: &mut SharedSpool) -> Result<usize, ReadError> {
        let mut pos = 0;
        while pos < bytes.len() {
            if !self.escape.is_empty() {
                self.escape.push(bytes[pos]);
                pos += 1;
                let len = match self.escape.as_slice() {
                    [b'\\', b'u', ..] if self.escape.len() < 6 => continue,
                    [b'\\', b'u', first, second, ..]
                        if matches!(first, b'd' | b'D')
                            && matches!(second, b'8'..=b'9' | b'a'..=b'b' | b'A'..=b'B')
                            && self.escape.len() < 12 =>
                    {
                        continue;
                    }
                    _ => self.escape.len(),
                };
                let mut token = [b'"'; 14];
                token[1..len + 1].copy_from_slice(&self.escape);
                let text: String = serde_json::from_slice(&token[..len + 2])
                    .map_err(|error| ReadError::Invalid(error.to_string()))?;
                self.escape.clear();
                let esc = text
                    .as_bytes()
                    .iter()
                    .any(|&b| matches!(b, b'"' | b'\\' | 0..=31));
                self.needs_escape |= esc;
                self.write(text.as_bytes(), esc, spool)?;
                continue;
            }
            let remaining = &bytes[pos..];
            let next = memchr::memchr2(b'"', b'\\', remaining).unwrap_or(remaining.len());
            self.raw(&remaining[..next], spool)?;
            pos += next;
            if pos == bytes.len() {
                break;
            }
            if !self.utf8_tail.is_empty() {
                return Err(ReadError::Invalid("incomplete UTF-8 in JSON string".into()));
            }
            let closed = bytes[pos] == b'"';
            pos += 1;
            if closed {
                self.closed = true;
                break;
            }
            if let Some(&next) = bytes.get(pos) {
                let decoded = match next {
                    b'"' | b'\\' | b'/' => Some(next),
                    b'n' => Some(b'\n'),
                    b'r' => Some(b'\r'),
                    b't' => Some(b'\t'),
                    b'b' => Some(8),
                    b'f' => Some(12),
                    _ => None,
                };
                if let Some(byte) = decoded {
                    let escape = byte != b'/';
                    self.needs_escape |= escape;
                    self.write(&[byte], escape, spool)?;
                    pos += 1;
                    continue;
                }
            }
            self.escape.push(b'\\');
        }
        Ok(pos)
    }

    fn raw(&mut self, mut bytes: &[u8], spool: &mut SharedSpool) -> Result<(), ReadError> {
        if bytes.is_empty() {
            return Ok(());
        }
        // Fast path for pure printable ASCII (covers 100% of Base64 payloads
        // and nearly all JSON keys/English text): single SIMD-friendly scan
        // proves valid UTF-8 and absence of control characters simultaneously.
        if self.utf8_tail.is_empty() && bytes.iter().all(|&b| (0x20..0x80).contains(&b)) {
            return self.write(bytes, false, spool);
        }
        if bytes.iter().any(|&b| b < 0x20) {
            return Err(ReadError::Invalid(
                "unescaped control character in JSON string".into(),
            ));
        }
        if !self.utf8_tail.is_empty() {
            while let Some((&byte, rest)) = bytes.split_first() {
                self.utf8_tail.push(byte);
                bytes = rest;
                match std::str::from_utf8(&self.utf8_tail) {
                    Ok(_) => {
                        let tail = std::mem::take(&mut self.utf8_tail);
                        self.write(&tail, false, spool)?;
                        break;
                    }
                    Err(error) if error.error_len().is_none() => continue,
                    Err(_) => {
                        return Err(ReadError::Invalid("invalid UTF-8 in JSON string".into()));
                    }
                }
            }
        }
        match std::str::from_utf8(bytes) {
            Ok(_) => self.write(bytes, false, spool),
            Err(error) if error.error_len().is_none() => {
                let (head, tail) = bytes.split_at(error.valid_up_to());
                self.utf8_tail.extend_from_slice(tail);
                self.write(head, false, spool)
            }
            Err(_) => Err(ReadError::Invalid("invalid UTF-8 in JSON string".into())),
        }
    }

    fn write(
        &mut self,
        bytes: &[u8],
        has_escape_chars: bool,
        spool: &mut SharedSpool,
    ) -> Result<(), ReadError> {
        if let Some(state) = &mut self.spooled {
            spool.write_bytes(bytes)?;
            state.digest.update(bytes);
            state.b64.update(bytes);
            state.needs_escape |= has_escape_chars;
            state.len += bytes.len() as u64;
            return Ok(());
        }
        if self.inline.len() + bytes.len() <= CHUNK {
            self.inline.extend_from_slice(bytes);
            return Ok(());
        }
        let take = CHUNK - self.inline.len();
        self.inline.extend_from_slice(&bytes[..take]);
        // Keep a data URL's MIME header visible to existing media codecs.
        let prefix_len = data_url_header_len(&self.inline);
        self.prefix = std::str::from_utf8(&self.inline[..prefix_len])
            .expect("data URL header was checked as UTF-8")
            .to_owned();
        let initial_body = &self.inline[prefix_len..];
        let tail = &bytes[take..];
        spool.ensure_writer()?.begin_part()?;
        let start = spool.end;
        spool.write_bytes(initial_body)?;
        spool.write_bytes(tail)?;
        let mut digest = ring::digest::Context::new(&ring::digest::SHA256);
        digest.update(initial_body);
        digest.update(tail);
        let mut b64 = StreamingBase64Validator::new();
        b64.update(initial_body);
        b64.update(tail);
        let needs_escape = self.needs_escape || has_escape_chars;
        let len = (initial_body.len() + tail.len()) as u64;
        self.inline = Vec::new();
        self.spooled = Some(SpooledStringState {
            start,
            len,
            digest,
            b64,
            needs_escape,
        });
        Ok(())
    }

    fn finish(self, spool: &mut SharedSpool, key: bool) -> Result<String, ReadError> {
        if let Some(state) = self.spooled {
            if key {
                return Err(ReadError::Invalid(format!(
                    "JSON key exceeds {CHUNK} bytes"
                )));
            }
            let digest = state.digest.finish();
            let marker = text_marker(digest.as_ref());
            spool.ranges.entry(marker.clone()).or_insert(SpoolRange {
                start: state.start,
                len: state.len,
                needs_escape: state.needs_escape,
                valid_base64: Some(state.b64.is_valid()),
                items: None,
            });
            Ok(self.prefix + &marker)
        } else {
            let text = String::from_utf8(self.inline).expect("JSON string was checked as UTF-8");
            if !key && text.contains(PREFIX) {
                // External strings cannot impersonate an earlier reference from the same request.
                return Ok(spool.store_whole(text.as_bytes(), self.needs_escape, None)?);
            }
            Ok(text)
        }
    }
}
