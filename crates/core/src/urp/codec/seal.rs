//! Carries sealed state through a client that speaks another protocol than its issuer.
//!
//! The client only has a place for one text. An envelope around the state names the issuer, so that
//! the next request does not hand it to a provider that cannot read it.

use crate::media::bytes;
use crate::payload::{self, SpoolWriter};
use crate::urp::{Protocol, Sealed};
use base64::{
    Engine as _,
    prelude::{BASE64_STANDARD, BASE64_URL_SAFE_NO_PAD},
    read::DecoderReader,
    write::EncoderWriter,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{self, Read};

const PREFIX: &str = "mz2.";
// Base64 of "monoize:mz2:". A whole number of triples lets us recognize the marker without
// decoding vendor signatures, and stream the JSON independently of the prefix.
const BYTES_PREFIX: &str = "bW9ub2l6ZTptejI6";
const VERSION: u8 = 2;

/// Clients keep envelopes in their history, so a member can be added but not renamed.
#[derive(Serialize, Deserialize)]
struct Envelope {
    v: u8,
    provider_type: Protocol,
    model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    format: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    alone: bool,
    payload: String,
}

/// The state as a client of `carrier` gets it. `model` is the one that answered, for state that does
/// not name its own, and is absent when the key wants no envelopes. State of the same protocol stays
/// as it is, unless the gateway named its model because the key asks for envelopes everywhere.
///
/// The state has to be complete, so a stream encoder collects the fragments of
/// [`Delta::Sealed`](crate::urp::Delta::Sealed) first. `None` means that the disk failed. The
/// client then gets the thought without its state.
pub(super) fn close(sealed: Sealed, carrier: Protocol, model: Option<&str>) -> Option<String> {
    let model = model.filter(|_| sealed.origin != carrier || sealed.model.is_some());
    // A bytes field cannot carry an arbitrary string even with issuer tracking off. Escape only
    // non-Base64 state in that case, without assigning a model to it.
    if model.is_none() && (carrier != Protocol::Gemini || bytes::is_base64(&sealed.value)) {
        return Some(sealed.value);
    }
    let Sealed {
        value,
        origin,
        model: issuer,
        format,
        alone,
    } = sealed;
    let envelope = Envelope {
        v: VERSION,
        provider_type: origin,
        model: model.map(|id| issuer.unwrap_or_else(|| id.to_owned())),
        format,
        alone,
        payload: value,
    };
    write(envelope, carrier)
        .inspect_err(|error| tracing::warn!(%error, "sealed reasoning state is lost"))
        .ok()
}

fn write(envelope: Envelope, carrier: Protocol) -> io::Result<String> {
    let (prefix, codec) = match carrier {
        Protocol::Gemini => (BYTES_PREFIX, &BASE64_STANDARD),
        _ => (PREFIX, &BASE64_URL_SAFE_NO_PAD),
    };
    if payload::has_large_text(&envelope.payload) {
        let scope = payload::current().ok_or_else(|| io::Error::other("no payload scope"))?;
        let mut writer = EncoderWriter::new(SpoolWriter::new()?, codec);
        payload::write_json(&mut writer, &serde_json::to_value(envelope)?, Some(&scope))?;
        let encoded = scope.insert(writer.finish()?.finish()?);
        return Ok(format!("{prefix}{encoded}"));
    }
    let data = serde_json::to_vec(&envelope)?;
    let mut encoded = String::with_capacity(prefix.len() + data.len().div_ceil(3) * 4);
    encoded.push_str(prefix);
    codec.encode_string(data, &mut encoded);
    Ok(encoded)
}

/// Opens an envelope of this gateway. `None` for any other value, which is then state of the
/// protocol that the client speaks.
pub(super) fn open(value: &Value) -> Option<Sealed> {
    let text = value.as_str()?;
    let envelope = if payload::has_large_text(text) {
        read_large(text)?
    } else if let Some(body) = text.strip_prefix(BYTES_PREFIX) {
        serde_json::from_slice(&BASE64_STANDARD.decode(body).ok()?).ok()?
    } else {
        let bytes = BASE64_URL_SAFE_NO_PAD.decode(text.strip_prefix(PREFIX)?);
        serde_json::from_slice(&bytes.ok()?).ok()?
    };
    let Envelope {
        v: VERSION,
        provider_type,
        model,
        format,
        alone,
        payload,
    } = envelope
    else {
        return None;
    };
    Some(Sealed {
        value: payload,
        origin: provider_type,
        model,
        format,
        alone,
    })
}

fn read_large(text: &str) -> Option<Envelope> {
    let mut reader = payload::text_reader(text).ok()?;
    let mut prefix = [0; BYTES_PREFIX.len()];
    reader.read_exact(&mut prefix).ok()?;
    let value = if prefix == BYTES_PREFIX.as_bytes() {
        payload::read_value(DecoderReader::new(reader, &BASE64_STANDARD))
    } else {
        let rest = prefix.strip_prefix(PREFIX.as_bytes())?.chain(reader);
        payload::read_value(DecoderReader::new(rest, &BASE64_URL_SAFE_NO_PAD))
    };
    serde_json::from_value(value.ok()?).ok()
}
