//! The issuer of a sealed state is known only to the gateway that sent it. Never unwrap in an
//! upstream decoder: another gateway's envelope is part of that upstream's opaque signature.

mod history;
mod wire;

pub(in crate::urp) use history::open_history;

use crate::media::bytes;
use crate::payload::{self, SpoolWriter};
use crate::urp::{Protocol, Sealed};
use base64::{
    Engine as _, prelude::BASE64_URL_SAFE_NO_PAD, read::DecoderReader, write::EncoderWriter,
};
use serde::{Deserialize, Serialize};
use std::io::{self, Read};

const PREFIX: &str = "mz2.";
const WRITE_V3: bool = false;

/// The original text format remains readable for stored histories.
#[derive(Serialize, Deserialize)]
struct Legacy {
    v: u8,
    provider_type: Protocol,
    model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    format: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    alone: bool,
    payload: String,
}

fn legacy(sealed: Sealed, model: &str) -> io::Result<String> {
    let envelope = Legacy {
        v: 2,
        provider_type: sealed.origin,
        model: sealed.model.unwrap_or_else(|| model.to_owned()),
        format: sealed.format,
        alone: sealed.alone,
        payload: sealed.value,
    };
    let encoded = if payload::has_large_text(&envelope.payload) {
        let scope = payload::current().ok_or_else(|| io::Error::other("no payload scope"))?;
        let mut writer = EncoderWriter::new(SpoolWriter::new()?, &BASE64_URL_SAFE_NO_PAD);
        payload::write_json(&mut writer, &serde_json::to_value(envelope)?, Some(&scope))?;
        scope.insert(writer.finish()?.finish()?)
    } else {
        BASE64_URL_SAFE_NO_PAD.encode(serde_json::to_vec(&envelope)?)
    };
    Ok(format!("{PREFIX}{encoded}"))
}

/// A client without envelopes gets the original text, except for a bytes field that cannot
/// carry it. Such a field can escape the text without attributing it to a model.
pub(super) fn close(sealed: Sealed, carrier: Protocol, model: Option<&str>) -> Option<String> {
    let model = model.filter(|_| sealed.origin != carrier || sealed.model.is_some());
    if model.is_none()
        && (!WRITE_V3 || carrier != Protocol::Gemini || bytes::is_base64(&sealed.value))
    {
        return Some(sealed.value);
    }
    let encoded = match model {
        Some(model) if !WRITE_V3 => legacy(sealed, model),
        _ => wire::write(sealed, model),
    };
    encoded
        .inspect_err(|error| tracing::warn!(%error, "sealed reasoning state is lost"))
        .ok()
}

fn read_legacy(text: &str) -> Option<Sealed> {
    let envelope: Legacy = if payload::has_large_text(text) {
        let mut reader = payload::text_reader(text).ok()?;
        reader.read_exact(&mut [0; PREFIX.len()]).ok()?;
        let decoder = DecoderReader::new(reader, &BASE64_URL_SAFE_NO_PAD);
        serde_json::from_value(payload::read_value(decoder).ok()?).ok()?
    } else {
        let bytes = BASE64_URL_SAFE_NO_PAD
            .decode(text.strip_prefix(PREFIX)?)
            .ok()?;
        serde_json::from_slice(&bytes).ok()?
    };
    (envelope.v == 2).then_some(Sealed {
        value: envelope.payload,
        origin: envelope.provider_type,
        model: Some(envelope.model),
        format: envelope.format,
        alone: envelope.alone,
        signs_text: false,
    })
}

/// Not an envelope, or an envelope that either opened or is damaged.
fn open(text: &str) -> Option<Option<Sealed>> {
    let mut buffer = [0; wire::MARKER.len()];
    let prefix = if payload::has_large_text(text) {
        let mut reader = payload::text_reader(text).ok()?;
        reader.read_exact(&mut buffer).ok()?;
        &buffer[..]
    } else {
        text.as_bytes()
    };
    if prefix.starts_with(wire::MARKER.as_bytes()) {
        Some(wire::read(text))
    } else if prefix.starts_with(PREFIX.as_bytes()) {
        Some(read_legacy(text))
    } else {
        None
    }
}

/// Per open signature. Only ambiguous text needs temporary storage; Base64 deltas need just
/// their byte count and alphabet. None has the size of one pointer on nodes without state.
#[derive(Default, Debug)]
pub(super) struct Fragments(Option<Box<Pending>>);

#[derive(Debug)]
enum Pending {
    Writing(wire::Chunks),
    Collect(Sealed),
}

impl Fragments {
    pub fn piece(
        &mut self,
        mut sealed: Sealed,
        complete: bool,
        carrier: Protocol,
        model: Option<&str>,
    ) -> Option<String> {
        if let Some(pending) = self.0.as_deref_mut() {
            match pending {
                Pending::Writing(chunks) => return chunks.push(&mut sealed, model?),
                Pending::Collect(held) => held.value.push_str(&sealed.value),
            }
            return None;
        }
        if complete || model.is_none() || (sealed.origin == carrier && sealed.model.is_none()) {
            return close(sealed, carrier, model);
        }
        let mut chunks = wire::Chunks::default();
        if WRITE_V3
            && !payload::has_large_text(&sealed.value)
            && let Some(piece) = chunks.push(&mut sealed, model?)
        {
            self.0 = Some(Box::new(Pending::Writing(chunks)));
            return Some(piece);
        }
        self.0 = Some(Box::new(Pending::Collect(sealed)));
        None
    }

    pub fn finish(&mut self, carrier: Protocol, model: Option<&str>) -> Option<String> {
        match *self.0.take()? {
            Pending::Writing(chunks) => Some(chunks.end()),
            Pending::Collect(sealed) => close(sealed, carrier, model),
        }
    }
}
