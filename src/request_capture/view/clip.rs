//! Keeps long texts out of a view until somebody asks for them.

use monoize_core::payload::{ID_LEN, PREFIX};
use serde_json::{Value, json};
use std::collections::HashMap;

const CLIP_OVER: usize = 2_000;
const HEAD_CHARS: usize = 400;

pub(super) struct Blob {
    /// `None` when it was too large.
    pub(super) text: Option<String>,
    pub(super) bytes: u64,
}

/// Where a text refers to a blob, and to which one.
pub(super) fn markers(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.match_indices(PREFIX).filter_map(|(start, _)| {
        let id = start + PREFIX.len()..start + PREFIX.len() + ID_LEN;
        let end = text.get(id.end..=id.end)?;
        let id = text.get(id)?;
        (end == "~" && id.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some((start, id))
    })
}

/// Replaces long texts by references. A reference is the digest of the text, so that the same text
/// has the same one on both sides of a comparison.
pub(super) struct Clipper<'a> {
    blobs: &'a HashMap<String, Blob>,
    wanted: Option<&'a str>,
    pub(super) found: Option<String>,
    /// References of texts that are nothing but a marker.
    known: HashMap<String, Value>,
}

impl<'a> Clipper<'a> {
    pub(super) fn new(blobs: &'a HashMap<String, Blob>, wanted: Option<&'a str>) -> Self {
        Self {
            blobs,
            wanted,
            found: None,
            known: HashMap::new(),
        }
    }

    pub(super) fn clip(&mut self, value: Value) -> Value {
        match value {
            Value::String(text) => self.text(text),
            Value::Array(items) => items.into_iter().map(|item| self.clip(item)).collect(),
            // It went through here before.
            Value::Object(fields) if fields.contains_key("$clip") => Value::Object(fields),
            Value::Object(fields) => fields
                .into_iter()
                .map(|(name, field)| (name, self.clip(field)))
                .collect(),
            value => value,
        }
    }

    /// Puts the texts back in, because a codec does not recognize a picture by its reference.
    pub(super) fn unclipped(&self, value: Value) -> Value {
        match value {
            Value::String(text) => {
                let referred = self.referred(&text);
                let is_whole = referred.iter().all(|(_, _, blob)| blob.text.is_some());
                match is_whole && !referred.is_empty() {
                    true => Value::String(joined(&text, &referred)),
                    false => Value::String(text),
                }
            }
            Value::Array(items) => items.into_iter().map(|it| self.unclipped(it)).collect(),
            Value::Object(fields) => fields
                .into_iter()
                .map(|(name, field)| (name, self.unclipped(field)))
                .collect(),
            value => value,
        }
    }

    fn referred<'t>(&self, text: &'t str) -> Vec<(usize, &'t str, &'a Blob)> {
        markers(text)
            .filter_map(|(start, id)| Some((start, id, self.blobs.get(id)?)))
            .collect()
    }

    fn text(&mut self, text: String) -> Value {
        if let Some(known) = self.known.get(&text) {
            return known.clone();
        }
        let referred = self.referred(&text);
        if referred.is_empty() {
            return match text.len() > CLIP_OVER {
                true => self.reference(text),
                false => Value::String(text),
            };
        }
        if let Some((_, id, blob)) = referred.iter().find(|(_, _, blob)| blob.text.is_none()) {
            return json!({"$clip": {
                "ref": id, "chars": blob.bytes, "head": "", "media": null, "omitted": true,
            }});
        }
        let shown = self.reference(joined(&text, &referred));
        self.known.insert(text, shown.clone());
        shown
    }

    fn reference(&mut self, text: String) -> Value {
        let digest = ring::digest::digest(&ring::digest::SHA256, text.as_bytes());
        let reference = hex::encode(digest);
        let clip = json!({"$clip": {
            "ref": reference,
            "chars": text.chars().count(),
            "head": text.chars().take(HEAD_CHARS).collect::<String>(),
            "media": media_type(&text),
            "omitted": false,
        }});
        if self.wanted == Some(reference.as_str()) {
            self.found = Some(text);
        }
        clip
    }
}

/// The text with the blobs in the places of their markers.
fn joined(text: &str, referred: &[(usize, &str, &Blob)]) -> String {
    let mut whole = String::new();
    let mut copied = 0;
    for (start, _, blob) in referred {
        whole.push_str(&text[copied..*start]);
        whole.push_str(blob.text.as_deref().unwrap_or_default());
        copied = start + PREFIX.len() + ID_LEN + 1;
    }
    whole.push_str(&text[copied..]);
    whole
}

fn media_type(text: &str) -> Option<&str> {
    const SIGNATURES: [(&str, &str); 4] = [
        ("iVBORw0KGgo", "image/png"),
        ("/9j/", "image/jpeg"),
        ("R0lGOD", "image/gif"),
        ("UklGR", "image/webp"),
    ];
    if let Some(url) = text.strip_prefix("data:") {
        let (media_type, _) = url.split_once(";base64,")?;
        return media_type.starts_with("image/").then_some(media_type);
    }
    let known = SIGNATURES.iter().find(|(start, _)| text.starts_with(start));
    known.map(|(_, media_type)| *media_type)
}
