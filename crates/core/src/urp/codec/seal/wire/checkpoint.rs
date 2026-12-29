//! Portable checkpoints are not vendor ciphertext, even on keys without reasoning envelopes.

use super::*;
use serde_json::Value;

pub(in crate::urp::codec) fn checkpoint(
    value: Value,
    model: &str,
    origin: Protocol,
) -> io::Result<String> {
    let header = Header {
        v: 3,
        p: origin,
        m: Some(Cow::Borrowed(model)),
        f: None,
        a: false,
        s: false,
        k: Kind::Checkpoint,
        e: Form::Json,
    };
    encode(header, payload::contains_large(&value), |mut out| {
        payload::write_json(&mut out, &value, payload::current().as_deref())
    })
}

pub(in crate::urp::codec) fn open_checkpoint(value: &Value) -> Option<(Protocol, String, Value)> {
    let (header, text) = Wire::new(value.as_str()?).open(Kind::Checkpoint)?;
    if header.e != Form::Json {
        return None;
    }
    let decoder = base64::read::DecoderReader::new(
        payload::text_reader(&text).ok()?,
        &base64::prelude::BASE64_STANDARD_NO_PAD,
    );
    Some((
        header.p,
        header.m?.into_owned(),
        payload::read_value(decoder).ok()?,
    ))
}
