//! What goes to an upstream, ready to be sent and recorded.

use crate::payload::JsonKind;
use crate::request_capture::{self, CallRecorder};
use crate::urp::codec::images::{FormField, form_from_fields};
use bytes::Bytes;
use reqwest::multipart::Form;
use serde_json::Value;

fn estimate_json_size(value: &Value) -> usize {
    match value {
        Value::Null => 4,
        Value::Bool(b) => {
            if *b {
                4
            } else {
                5
            }
        }
        Value::Number(_) => 16,
        Value::String(s) => s.len().saturating_add(2),
        Value::Array(items) => items.iter().fold(2usize, |acc, item| {
            acc.saturating_add(estimate_json_size(item))
                .saturating_add(1)
        }),
        Value::Object(map) => map.iter().fold(2usize, |acc, (k, v)| {
            acc.saturating_add(k.len())
                .saturating_add(4)
                .saturating_add(estimate_json_size(v))
        }),
    }
}

fn serialize_value_compact(value: &Value) -> Vec<u8> {
    let est = estimate_json_size(value);
    let cap = est
        .saturating_add((est >> 6).min(64 * 1024))
        .saturating_add(64);
    let mut buf = Vec::with_capacity(cap);
    crate::payload::write_json(&mut buf, value, None)
        .expect("serializing a JSON value into memory cannot fail");
    if buf.capacity().saturating_sub(buf.len()) > 64 * 1024 {
        buf.shrink_to_fit();
    }
    buf
}

/// An upstream JSON request body serialized once (FP6j-2). The bytes equal
/// `serde_json::to_vec` of the source value, so the caller can drop that value
/// before awaiting the upstream response.
pub struct JsonBody {
    /// Shared with a capture of the request.
    pub(super) bytes: Bytes,
    pub(super) large: Option<Value>,
    estimated_bytes: usize,
    /// What the upstream answers to it.
    pub(super) answer: JsonKind,
}

impl JsonBody {
    pub fn new(value: &Value) -> Self {
        if crate::payload::contains_large(value) {
            let estimated_bytes = crate::payload::expanded_json_len(value);
            return Self {
                bytes: Bytes::new(),
                large: Some(value.clone()),
                estimated_bytes,
                answer: JsonKind::Response,
            };
        }
        let bytes = Bytes::from(serialize_value_compact(value));
        let estimated_bytes = bytes.len();
        Self {
            bytes,
            large: None,
            estimated_bytes,
            answer: JsonKind::Response,
        }
    }

    /// Consumes `value` directly so spooled large bodies never deep-clone the
    /// JSON tree before streaming.
    pub fn from_value(value: Value) -> Self {
        if crate::payload::contains_large(&value) {
            let estimated_bytes = crate::payload::expanded_json_len(&value);
            return Self {
                bytes: Bytes::new(),
                large: Some(value),
                estimated_bytes,
                answer: JsonKind::Response,
            };
        }
        let bytes = Bytes::from(serialize_value_compact(&value));
        let estimated_bytes = bytes.len();
        Self {
            bytes,
            large: None,
            estimated_bytes,
            answer: JsonKind::Response,
        }
    }

    pub(crate) fn expecting(self, answer: JsonKind) -> Self {
        Self { answer, ..self }
    }

    pub(super) fn is_spooled(&self) -> bool {
        self.large.is_some()
    }

    pub fn byte_len(&self) -> usize {
        self.estimated_bytes
    }

    /// UTF-8 text of the body, for transports that send text frames.
    pub fn into_string(self) -> String {
        String::from_utf8(self.bytes.into()).expect("serde_json always writes UTF-8")
    }

    pub(super) fn record(&self) -> Option<CallRecorder> {
        let attempt = request_capture::current_attempt()?;
        Some(match &self.large {
            Some(value) => attempt.call_json("http", value.clone()),
            None => attempt.call_text("http", self.bytes.clone()),
        })
    }
}

/// A multipart form that is ready to be sent.
pub(crate) struct FormBody {
    pub(super) form: Form,
    pub(super) call: Option<CallRecorder>,
}

impl FormBody {
    pub(crate) fn new(fields: Vec<FormField>) -> Result<Self, String> {
        let call = request_capture::current_attempt()
            .map(|attempt| attempt.call_json("http", request_capture::form_as_json(&fields)));
        let form = form_from_fields(fields)?;
        Ok(Self { form, call })
    }
}
