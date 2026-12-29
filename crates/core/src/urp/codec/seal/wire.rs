//! A byte carrier for reasoning and checkpoints. A client concatenates stream deltas verbatim.
//! The marker and length occupy four Base64 quanta. Spaces pad the JSON header to a whole
//! number of triples. Payload quanta follow directly, not through another Base64 encoder.
//! Only the last quartet can need filler. The final nine bytes record its original spelling and
//! the payload length, so an interrupted stream is distinguishable from a complete signature.

use crate::payload::{self, SpoolText, SpoolWriter};
use crate::urp::{Protocol, Sealed};
use base64::{Engine as _, prelude::BASE64_STANDARD as B64, write::EncoderWriter};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::io::{self, Read, Write};

pub(super) mod checkpoint;

pub(super) const MARKER: &str = "mz3Monoize00";
const START: usize = MARKER.len() + 4;
const END: usize = 12;
const URL: u8 = 4;
const MAX_HEADER: usize = 65_535;

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Form {
    Base64,
    Text,
    Json,
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Kind {
    State,
    Checkpoint,
}

/// Stored in client histories. Accept additional members, but never rename existing ones.
#[derive(Serialize, Deserialize)]
struct Header<'a> {
    v: u8,
    p: Protocol,
    m: Option<Cow<'a, str>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    f: Option<Cow<'a, str>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    a: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    s: bool,
    k: Kind,
    e: Form,
}

impl<'a> Header<'a> {
    fn state(sealed: &'a Sealed, model: Option<&'a str>, form: Form) -> Self {
        Self {
            v: 3,
            p: sealed.origin,
            m: model.map(|name| Cow::Borrowed(sealed.model.as_deref().unwrap_or(name))),
            f: sealed.format.as_deref().map(Cow::Borrowed),
            a: sealed.alone,
            s: sealed.signs_text,
            k: Kind::State,
            e: form,
        }
    }

    fn write(&self, reserve: usize) -> io::Result<String> {
        let mut json = serde_json::to_vec(self)?;
        if json.len() > MAX_HEADER {
            return Err(io::Error::other("state header too large"));
        }
        json.resize(json.len().next_multiple_of(3), b' ');
        let mut text = String::with_capacity(START + json.len() / 3 * 4 + reserve + END + 3);
        text.push_str(MARKER);
        B64.encode_string(&(json.len() as u32).to_be_bytes()[1..], &mut text);
        B64.encode_string(json, &mut text);
        Ok(text)
    }
}

/// The payload alphabet can remain ambiguous until the final fragment. No need to guess
/// whether a provider pads it or uses URL-safe characters at the start of a stream.
#[derive(Default, Debug)]
pub(in crate::urp::codec) struct Chunks {
    len: u64,
    standard: bool,
    url: bool,
    padding: u8,
    damaged: bool,
}

impl Chunks {
    fn scan(&mut self, text: &str) -> bool {
        let body = text.trim_end_matches('=');
        let pad = text.len() - body.len();
        if (self.padding > 0 && !body.is_empty()) || pad > 2 {
            return false;
        }
        self.padding += pad as u8;
        self.len += text.len() as u64;
        let mut valid = true;
        for b in body.bytes() {
            let standard = (b == b'+') | (b == b'/');
            let url = (b == b'-') | (b == b'_');
            self.standard |= standard;
            self.url |= url;
            valid &= b.is_ascii_alphanumeric() | standard | url;
        }
        valid && self.padding <= 2 && !(self.standard && self.url)
    }

    fn finish(&self, output: &mut String) {
        let mut end = [0; 9];
        end[0] = if self.damaged {
            255
        } else {
            self.padding | (u8::from(self.url) * URL)
        };
        end[1..].copy_from_slice(&self.len.to_be_bytes());
        output.extend(std::iter::repeat_n('A', (4 - self.len as usize % 4) % 4));
        B64.encode_string(end, output);
    }

    /// Called only for deltas of a signature. A non-alphabet first piece requires the complete
    /// node instead. Never commit a footer for a stream that changed spelling halfway through.
    pub(super) fn push(&mut self, sealed: &mut Sealed, model: &str) -> Option<String> {
        let first = self.len == 0;
        if self.damaged {
            return None;
        }
        if !self.scan(&sealed.value) {
            if first {
                *self = Self::default();
            } else {
                self.damaged = true;
            }
            return None;
        }
        let mut output = if first {
            Header::state(sealed, Some(model), Form::Base64)
                .write(sealed.value.len())
                .ok()?
        } else {
            String::new()
        };
        let mut piece = std::mem::take(&mut sealed.value);
        normalize(&mut piece);
        if first {
            output.push_str(&piece);
            Some(output)
        } else {
            Some(piece)
        }
    }

    pub(in crate::urp::codec) fn end(self) -> String {
        let mut suffix = String::with_capacity(END + 3);
        self.finish(&mut suffix);
        suffix
    }
}

fn normalize(text: &mut String) {
    if text.contains(['-', '_', '=']) {
        *text = text
            .chars()
            .map(|ch| match ch {
                '-' => '+',
                '_' => '/',
                '=' => 'A',
                ch => ch,
            })
            .collect();
    }
}

fn restore_url(text: &mut String) {
    *text = text
        .chars()
        .map(|ch| match ch {
            '+' => '-',
            '/' => '_',
            ch => ch,
        })
        .collect();
}

/// Only external strings are read here. A large JSON string has exactly one spool range.
struct Wire<'a> {
    text: &'a str,
    spool: Option<SpoolText>,
}

impl<'a> Wire<'a> {
    fn new(text: &'a str) -> Self {
        let spool = payload::current().and_then(|scope| scope.lookup_exact(text));
        Self { text, spool }
    }

    fn len(&self) -> usize {
        self.spool
            .as_ref()
            .map_or(self.text.len(), |s| s.len() as usize)
    }

    fn read(&self, start: usize, bytes: &mut [u8]) -> Option<()> {
        if let Some(spool) = &self.spool {
            return spool.reader_at(start as u64).ok()?.read_exact(bytes).ok();
        }
        bytes.copy_from_slice(self.text.as_bytes().get(start..start + bytes.len())?);
        Some(())
    }

    /// The body is the original text except for the alphabet and the final quartet. A large
    /// standard body stays in the same spool even when the header and trailer are removed.
    fn body(&self, start: usize, size: usize, pad: u8, url: bool) -> Option<String> {
        let digits = size.checked_sub(pad as usize)?;
        let full = digits / 4 * 4;
        let mut body = if let Some(spool) = &self.spool {
            spool.base64_view(start..start + full)?
        } else {
            self.text.get(start..start + full)?.to_owned()
        };
        if digits % 4 != 0 || pad != 0 {
            let mut tail = [0; 4];
            self.read(start + full, &mut tail)?;
            let used = digits - full;
            if tail[used..].iter().any(|b| *b != b'A') {
                return None;
            }
            body.push_str(std::str::from_utf8(&tail[..used]).ok()?);
        }
        if url {
            if self.spool.is_some() {
                body = payload::rewrite_large(&body, |piece, _| restore_url(piece)).ok()?;
            } else {
                restore_url(&mut body);
            }
        }
        body.extend(std::iter::repeat_n('=', pad as usize));
        Some(body)
    }

    fn open(&self, expected: Kind) -> Option<(Header<'static>, String)> {
        let len = self.len();
        if len < START + END || !len.is_multiple_of(4) {
            return None;
        }
        let mut prefix = [0; START];
        self.read(0, &mut prefix)?;
        let mut length = [0u8; 4];
        B64.decode_slice(prefix.strip_prefix(MARKER.as_bytes())?, &mut length[1..])
            .ok()?;
        let size = u32::from_be_bytes(length) as usize;
        if size == 0 || size > MAX_HEADER || !size.is_multiple_of(3) {
            return None;
        }
        let start = START + size / 3 * 4;
        let mut tail = [0; END];
        self.read(len - END, &mut tail)?;
        let mut end = [0u8; 9];
        B64.decode_slice(tail, &mut end).ok()?;
        let payload = usize::try_from(u64::from_be_bytes(end[1..].try_into().ok()?)).ok()?;
        let pad = end[0] & 3;
        if end[0] > URL + 2
            || pad > 2
            || payload == 0
            || payload.checked_next_multiple_of(4)? != len.checked_sub(start + END)?
        {
            return None;
        }
        let mut header = vec![0; start - START];
        self.read(START, &mut header)?;
        let header: Header<'static> = serde_json::from_slice(&B64.decode(header).ok()?).ok()?;
        if header.v != 3 || header.k != expected {
            return None;
        }
        Some((header, self.body(start, payload, pad, end[0] & URL != 0)?))
    }
}

pub(super) fn read(text: &str) -> Option<Sealed> {
    let (header, mut value) = Wire::new(text).open(Kind::State)?;
    match header.e {
        Form::Text if payload::has_large_text(&value) => {
            let reader = payload::text_reader(&value).ok()?;
            let decoder =
                base64::read::DecoderReader::new(reader, &base64::prelude::BASE64_STANDARD_NO_PAD);
            value = payload::spool_utf8(decoder).ok()?;
        }
        Form::Text => {
            value = String::from_utf8(
                base64::prelude::BASE64_STANDARD_NO_PAD
                    .decode(&value)
                    .ok()?,
            )
            .ok()?
        }
        Form::Json => return None,
        Form::Base64 => {}
    }
    Some(Sealed {
        value,
        origin: header.p,
        model: header.m.map(Cow::into_owned),
        format: header.f.map(Cow::into_owned),
        alone: header.a,
        signs_text: header.s,
    })
}

fn encode(
    header: Header<'_>,
    large: bool,
    write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
) -> io::Result<String> {
    let mut text = header.write(0)?;
    let mut bytes = Vec::new();
    let mut spool = large.then(SpoolWriter::new).transpose()?;
    let writer: &mut dyn Write = match &mut spool {
        Some(spool) => spool,
        None => &mut bytes,
    };
    let mut encoder = EncoderWriter::new(writer, &base64::prelude::BASE64_STANDARD_NO_PAD);
    write(&mut encoder)?;
    encoder.finish()?;
    drop(encoder);
    let len = if let Some(spool) = spool {
        let spool = spool.finish()?;
        let len = spool.len();
        text.push_str(
            &payload::current()
                .ok_or_else(|| io::Error::other("no payload scope"))?
                .insert(spool),
        );
        len
    } else {
        text.push_str(std::str::from_utf8(&bytes).expect("Base64"));
        bytes.len() as u64
    };
    Chunks {
        len,
        ..Default::default()
    }
    .finish(&mut text);
    Ok(text)
}

pub(super) fn write(mut sealed: Sealed, model: Option<&str>) -> io::Result<String> {
    let mut chunks = Chunks::default();
    let wire = Wire::new(&sealed.value);
    let mut body = None;
    let large = payload::has_large_text(&sealed.value);
    let alphabet = if !large {
        chunks.scan(&sealed.value)
    } else if let Some(spool) = &wire.spool
        && payload::is_validated_base64(&sealed.value) == Some(true)
    {
        let end = wire.len() - 4;
        let mut last = [0; 4];
        wire.read(end, &mut last)
            .ok_or_else(|| io::Error::other("short state"))?;
        chunks.len = wire.len() as u64;
        chunks.padding = last.iter().filter(|&&b| b == b'=').count() as u8;
        let mut part = spool
            .base64_view(0..end)
            .ok_or_else(|| io::Error::other("missing state"))?;
        for byte in last {
            part.push(if byte == b'=' { 'A' } else { byte as char });
        }
        body = Some(part);
        true
    } else {
        let mut valid = true;
        payload::read_utf8_chunks(payload::text_reader(&sealed.value)?, |piece| {
            valid &= chunks.scan(piece);
            Ok(())
        })?;
        if valid {
            body = Some(payload::rewrite_large(&sealed.value, |piece, _| {
                normalize(piece)
            })?);
        }
        valid
    };
    if !alphabet {
        return encode(
            Header::state(&sealed, model, Form::Text),
            large,
            |mut out| io::copy(&mut payload::text_reader(&sealed.value)?, &mut out).map(|_| ()),
        );
    }
    let mut output = Header::state(&sealed, model, Form::Base64).write(sealed.value.len())?;
    let mut data = body.unwrap_or_else(|| std::mem::take(&mut sealed.value));
    if !large {
        normalize(&mut data);
    }
    output.push_str(&data);
    chunks.finish(&mut output);
    Ok(output)
}
