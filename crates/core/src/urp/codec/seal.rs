//! The issuer of a sealed state is known only to the gateway that sent it. Never unwrap in an
//! upstream decoder: another gateway's envelope is part of that upstream's opaque signature.

mod history;
mod wire;

pub(in crate::urp) use history::open_history;

use crate::media::bytes;
use crate::payload;
use crate::urp::{Protocol, Sealed};
use base64::{Engine as _, prelude::BASE64_URL_SAFE_NO_PAD, read::DecoderReader};
use serde::Deserialize;
use std::io::Read;

const PREFIX: &str = "mz2.";

/// The original text format remains readable for stored histories.
#[derive(Deserialize)]
struct Legacy {
    v: u8,
    provider_type: Protocol,
    model: String,
    format: Option<String>,
    #[serde(default)]
    alone: bool,
    payload: String,
}

/// A client without envelopes gets the original text, except for a bytes field that cannot
/// carry it. Such a field can escape the text without attributing it to a model.
pub(super) fn close(sealed: Sealed, carrier: Protocol, model: Option<&str>) -> Option<String> {
    let model = model.filter(|_| sealed.origin != carrier || sealed.model.is_some());
    if model.is_none() && (carrier != Protocol::Gemini || bytes::is_base64(&sealed.value)) {
        return Some(sealed.value);
    }
    wire::write(sealed, model)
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
        payload::read_packed(&bytes).ok()?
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

fn marker(text: &str) -> Option<&'static str> {
    let mut buffer = [0; wire::MARKER.len()];
    let prefix = if payload::has_large_text(text) {
        let mut reader = payload::text_reader(text).ok()?;
        reader.read_exact(&mut buffer).ok()?;
        &buffer[..]
    } else {
        text.as_bytes()
    };
    if prefix.starts_with(wire::MARKER.as_bytes()) {
        Some(wire::MARKER)
    } else if prefix.starts_with(PREFIX.as_bytes()) {
        Some(PREFIX)
    } else {
        None
    }
}

pub(in crate::urp) fn enveloped(text: &str) -> bool {
    marker(text).is_some()
}

/// Not an envelope, or an envelope that either opened or is damaged.
fn open(text: &str) -> Option<Option<Sealed>> {
    marker(text).map(|prefix| match prefix {
        PREFIX => read_legacy(text),
        _ => wire::read(text),
    })
}

pub(super) use wire::checkpoint::{checkpoint, open_checkpoint};
