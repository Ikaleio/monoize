use super::contains_prefix;
use crate::payload::{CHUNK, MIN_MARKER_LEN, PREFIX, Part, Payload, SPOOL_IO_CHUNK, SpoolText};
use bytes::{Bytes, BytesMut};
use serde_json::Value;
use std::collections::VecDeque;
use std::io::{self, Write};

pub(in crate::payload) enum JsonSegment {
    Bytes(Bytes),
    Spool { source: SpoolText, offset: u64 },
}

/// Flattens `value` into a queue of inline JSON byte chunks and `SpoolText`
/// references. Inline text is serialized once into bounded `SPOOL_IO_CHUNK`
/// chunks so `json_stream` can yield everything on demand with zero parked
/// blocking threads.
pub(in crate::payload) fn build_segments(
    value: &Value,
    payload: Option<&Payload>,
) -> io::Result<VecDeque<JsonSegment>> {
    struct Builder {
        segments: VecDeque<JsonSegment>,
        buf: BytesMut,
    }
    impl Builder {
        fn flush_buf(&mut self) {
            if !self.buf.is_empty() {
                let bytes = self.buf.split().freeze();
                self.segments.push_back(JsonSegment::Bytes(bytes));
            }
        }
        fn maybe_flush(&mut self) {
            if self.buf.len() >= SPOOL_IO_CHUNK {
                self.flush_buf();
            }
        }
        fn push_slice(&mut self, data: &[u8]) {
            self.buf.extend_from_slice(data);
            self.maybe_flush();
        }
    }
    impl Write for Builder {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.push_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn visit(builder: &mut Builder, value: &Value, payload: Option<&Payload>) -> io::Result<()> {
        match value {
            Value::String(text) => {
                if let Some(source) = payload.and_then(|payload| payload.list(text)) {
                    builder.flush_buf();
                    let list = JsonSegment::Spool { source, offset: 0 };
                    builder.segments.push_back(list);
                    return Ok(());
                }
                builder.push_slice(b"\"");
                match payload {
                    Some(payload)
                        if !payload.is_empty()
                            && text.len() >= MIN_MARKER_LEN
                            && contains_prefix(text.as_bytes()) =>
                    {
                        for part in payload.parts(text) {
                            match part {
                                Part::Inline(inline) => {
                                    write_escaped(builder, inline.as_bytes())?;
                                }
                                Part::Spool(source) => {
                                    builder.flush_buf();
                                    builder
                                        .segments
                                        .push_back(JsonSegment::Spool { source, offset: 0 });
                                }
                            }
                        }
                    }
                    _ => write_escaped(builder, text.as_bytes())?,
                }
                builder.push_slice(b"\"");
                Ok(())
            }
            Value::Array(items) => {
                builder.push_slice(b"[");
                for (i, item) in items.iter().enumerate() {
                    if i != 0 {
                        builder.push_slice(b",");
                    }
                    visit(builder, item, payload)?;
                }
                builder.push_slice(b"]");
                Ok(())
            }
            Value::Object(fields) => {
                builder.push_slice(b"{");
                for (i, (key, val)) in fields.iter().enumerate() {
                    if i != 0 {
                        builder.push_slice(b",");
                    }
                    builder.push_slice(b"\"");
                    write_escaped(builder, key.as_bytes())?;
                    builder.push_slice(b"\":");
                    visit(builder, val, payload)?;
                }
                builder.push_slice(b"}");
                Ok(())
            }
            _ => serde_json::to_writer(&mut *builder, value).map_err(io::Error::other),
        }
    }

    let mut builder = Builder {
        segments: VecDeque::new(),
        buf: BytesMut::with_capacity(CHUNK),
    };
    let active_payload = payload.filter(|p| !p.is_empty());
    visit(&mut builder, value, active_payload)?;
    builder.flush_buf();
    Ok(builder.segments)
}

pub(crate) fn write_json(
    out: &mut impl Write,
    value: &Value,
    payload: Option<&Payload>,
) -> io::Result<()> {
    let active_payload = payload.filter(|p| !p.is_empty());
    let mut chunk_buf = Vec::new();
    write_json_inner(out, value, active_payload, &mut chunk_buf)
}

fn write_spool_text(
    out: &mut impl Write,
    source: &SpoolText,
    chunk_buf: &mut Vec<u8>,
) -> io::Result<()> {
    if chunk_buf.is_empty() {
        chunk_buf.resize(SPOOL_IO_CHUNK, 0);
    }
    let mut offset = 0u64;
    let total = source.len();
    let needs_escape = source.needs_escape();
    while offset < total {
        let n = source.read_at(offset, chunk_buf)?;
        if n == 0 {
            break;
        }
        if needs_escape {
            write_escaped(out, &chunk_buf[..n])?;
        } else {
            out.write_all(&chunk_buf[..n])?;
        }
        offset += n as u64;
    }
    Ok(())
}

/// Writes a large text as a JSON string, or as the JSON list that it stands for.
pub(crate) fn write_spooled(out: &mut impl Write, source: &SpoolText) -> io::Result<()> {
    let mut chunk_buf = Vec::new();
    if source.items.is_some() {
        return write_spool_text(out, source, &mut chunk_buf);
    }
    out.write_all(b"\"")?;
    write_spool_text(out, source, &mut chunk_buf)?;
    out.write_all(b"\"")
}

fn write_json_string(
    out: &mut impl Write,
    text: &str,
    payload: Option<&Payload>,
    chunk_buf: &mut Vec<u8>,
) -> io::Result<()> {
    if let Some(list) = payload.and_then(|payload| payload.list(text)) {
        return write_spool_text(out, &list, chunk_buf);
    }
    out.write_all(b"\"")?;
    match payload {
        Some(payload) if text.contains(PREFIX) => {
            for part in payload.parts(text) {
                match part {
                    Part::Inline(inline) => write_escaped(out, inline.as_bytes())?,
                    Part::Spool(source) => write_spool_text(out, &source, chunk_buf)?,
                }
            }
        }
        _ => write_escaped(out, text.as_bytes())?,
    }
    out.write_all(b"\"")
}

/// Writes `value` like `write_json`, but emits object keys in byte order.
/// `serde_json::Map` keeps insertion order, so digests and history prefix
/// comparisons use this form to stay independent of how each map was built.
/// Without spool expansion, the bytes equal `serde_json` output without
/// `preserve_order`, which keeps existing digests stable.
pub(crate) fn write_json_sorted(
    out: &mut impl Write,
    value: &Value,
    payload: Option<&Payload>,
) -> io::Result<()> {
    let mut chunk_buf = Vec::new();
    write_json_sorted_inner(
        out,
        value,
        payload.filter(|p| !p.is_empty()),
        &mut chunk_buf,
    )
}

fn write_array<'a, W: Write>(
    out: &mut W,
    items: &'a [Value],
    mut write_item: impl FnMut(&mut W, &'a Value) -> io::Result<()>,
) -> io::Result<()> {
    out.write_all(b"[")?;
    for (i, item) in items.iter().enumerate() {
        if i != 0 {
            out.write_all(b",")?;
        }
        write_item(out, item)?;
    }
    out.write_all(b"]")
}

fn write_object<'a, W: Write>(
    out: &mut W,
    fields: impl Iterator<Item = (&'a String, &'a Value)>,
    mut write_value: impl FnMut(&mut W, &'a Value) -> io::Result<()>,
) -> io::Result<()> {
    out.write_all(b"{")?;
    for (i, (key, value)) in fields.enumerate() {
        if i != 0 {
            out.write_all(b",")?;
        }
        out.write_all(b"\"")?;
        write_escaped(out, key.as_bytes())?;
        out.write_all(b"\":")?;
        write_value(out, value)?;
    }
    out.write_all(b"}")
}

fn write_json_inner<W: Write>(
    out: &mut W,
    value: &Value,
    payload: Option<&Payload>,
    chunk_buf: &mut Vec<u8>,
) -> io::Result<()> {
    match value {
        Value::String(text) => write_json_string(out, text, payload, chunk_buf),
        Value::Array(items) => write_array(out, items, |out, item| {
            write_json_inner(out, item, payload, chunk_buf)
        }),
        Value::Object(fields) => write_object(out, fields.iter(), |out, item| {
            write_json_inner(out, item, payload, chunk_buf)
        }),
        _ => serde_json::to_writer(out, value).map_err(io::Error::other),
    }
}

fn write_json_sorted_inner<W: Write>(
    out: &mut W,
    value: &Value,
    payload: Option<&Payload>,
    chunk_buf: &mut Vec<u8>,
) -> io::Result<()> {
    let write_item = |out: &mut W, item: &Value| -> io::Result<()> {
        write_json_sorted_inner(out, item, payload, chunk_buf)
    };
    match value {
        Value::Array(items) => write_array(out, items, write_item),
        // Most maps are tiny; skip the scratch allocation when already ordered.
        Value::Object(fields) if fields.keys().is_sorted() => {
            write_object(out, fields.iter(), write_item)
        }
        Value::Object(fields) => {
            let mut sorted: Vec<_> = fields.iter().collect();
            sorted.sort_unstable_by(|a, b| a.0.cmp(b.0));
            write_object(out, sorted.into_iter(), write_item)
        }
        _ => write_json_inner(out, value, payload, chunk_buf),
    }
}

#[inline]
pub(super) fn next_json_escape_pos(bytes: &[u8]) -> Option<usize> {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;
    const QUOTE: u64 = 0x2222_2222_2222_2222;
    const BSLASH: u64 = 0x5c5c_5c5c_5c5c_5c5c;
    const CTRL_ADD: u64 = 0x6060_6060_6060_6060; // 0x80 - 0x20

    let mut i = 0;
    let len = bytes.len();
    // Let LLVM vectorize long runs of text and inline media. Only the block
    // containing an escape needs the exact byte position.
    while let Some((block, _)) = bytes[i..].split_first_chunk::<64>() {
        let special = block.iter().fold(false, |found, &b| {
            found | (b < 0x20) | (b == b'"') | (b == b'\\')
        });
        if special {
            break;
        }
        i += block.len();
    }
    while i + 8 <= len {
        let word = u64::from_ne_bytes(bytes[i..i + 8].try_into().unwrap());
        // Byte < 0x20 iff byte is ASCII (< 0x80) and (byte + 0x60) < 0x80.
        let has_ctrl = !word & !((word & !HI) + CTRL_ADD) & HI;
        let q = word ^ QUOTE;
        let has_quote = q.wrapping_sub(LO) & !q & HI;
        let b = word ^ BSLASH;
        let has_bslash = b.wrapping_sub(LO) & !b & HI;
        let mask = has_ctrl | has_quote | has_bslash;
        if mask != 0 {
            #[cfg(target_endian = "little")]
            let offset = (mask.trailing_zeros() >> 3) as usize;
            #[cfg(target_endian = "big")]
            let offset = (mask.leading_zeros() >> 3) as usize;
            return Some(i + offset);
        }
        i += 8;
    }
    while i < len {
        let b = bytes[i];
        if b < 0x20 || b == b'"' || b == b'\\' {
            return Some(i);
        }
        i += 1;
    }
    None
}

pub(crate) fn write_escaped(out: &mut impl Write, mut bytes: &[u8]) -> io::Result<()> {
    while let Some(i) = next_json_escape_pos(bytes) {
        out.write_all(&bytes[..i])?;
        let escaped: &[u8] = match bytes[i] {
            b'"' => br#"\""#,
            b'\\' => br#"\\"#,
            b'\n' => br#"\n"#,
            b'\r' => br#"\r"#,
            b'\t' => br#"\t"#,
            8 => br#"\b"#,
            12 => br#"\f"#,
            control => {
                write!(out, "\\u{control:04x}")?;
                bytes = &bytes[i + 1..];
                continue;
            }
        };
        out.write_all(escaped)?;
        bytes = &bytes[i + 1..];
    }
    out.write_all(bytes)
}
