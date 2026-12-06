use crate::urp::is_internal_key;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

pub(crate) fn is_chat_opaque(value: &Value) -> bool {
    value.as_str().is_some_and(|text| !text.is_empty())
}

pub(crate) fn merge_chat_json(target: &mut Value, source: Value) {
    match (target, source) {
        (Value::Object(target), Value::Object(source)) => {
            for (key, value) in source {
                match target.entry(key) {
                    serde_json::map::Entry::Occupied(mut entry) => {
                        merge_chat_json(entry.get_mut(), value)
                    }
                    serde_json::map::Entry::Vacant(entry) => {
                        entry.insert(value);
                    }
                }
            }
        }
        (target, source) => *target = source,
    }
}

#[derive(Debug, Clone)]
pub struct ChatWirePath(Arc<Path>);

#[derive(Debug)]
struct Path {
    wire: Box<str>,
    segments: Box<[Range<usize>]>,
}

impl PartialEq for ChatWirePath {
    fn eq(&self, other: &Self) -> bool {
        self.0.wire == other.0.wire
    }
}

impl Serialize for ChatWirePath {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0.wire)
    }
}

impl<'de> Deserialize<'de> for ChatWirePath {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = Box::<str>::deserialize(deserializer)?;
        let mut offset = 0;
        let segments = wire
            .split('.')
            .map(|key| {
                let start = offset;
                offset += key.len() + 1;
                start..start + key.len()
            })
            .collect();
        Ok(Self(Arc::new(Path { wire, segments })))
    }
}

impl ChatWirePath {
    pub(super) fn is_valid(&self) -> bool {
        self.0.segments.len() <= 8
            && self.0.segments.iter().all(|range| {
                let segment = &self.0.wire[range.clone()];
                !segment.is_empty()
                    && segment
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
            })
    }

    fn root(&self) -> &str {
        &self.0.wire[self.0.segments[0].clone()]
    }

    pub(crate) fn read_nonempty_str<'a>(&self, obj: &'a Map<String, Value>) -> Option<&'a str> {
        let (last, parents) = self.0.segments.split_last().expect("nonempty path");
        let mut obj = obj;
        for parent in parents {
            obj = obj.get(&self.0.wire[parent.clone()])?.as_object()?;
        }
        obj.get(&self.0.wire[last.clone()])
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
    }

    pub(crate) fn write(&self, obj: &mut Map<String, Value>, value: Value) {
        let (last, parents) = self.0.segments.split_last().expect("nonempty path");
        let mut obj = obj;
        for parent in parents {
            let entry = obj
                .entry(&self.0.wire[parent.clone()])
                .or_insert(Value::Null);
            if !entry.is_object() {
                *entry = Value::Object(Map::new());
            }
            obj = entry.as_object_mut().expect("object inserted above");
        }
        obj.insert(self.0.wire[last.clone()].to_owned(), value);
    }

    pub(crate) fn clone_opaque_extra(&self, key: &str, value: &Value) -> Option<Value> {
        self.clone_extra(key, value, is_chat_opaque)
    }

    fn clone_extra(&self, key: &str, value: &Value, owned: fn(&Value) -> bool) -> Option<Value> {
        if key != self.root() {
            return Some(value.clone());
        }
        self.clone_without_leaf(value, &self.0.segments[1..], owned)
    }

    fn clone_without_leaf(
        &self,
        value: &Value,
        tail: &[Range<usize>],
        owned: fn(&Value) -> bool,
    ) -> Option<Value> {
        let Some((next, rest)) = tail.split_first() else {
            return (!owned(value)).then(|| value.clone());
        };
        let key = &self.0.wire[next.clone()];
        let Some(object) = value.as_object().filter(|object| object.contains_key(key)) else {
            return Some(value.clone());
        };
        let remaining: Map<_, _> = object
            .iter()
            .filter_map(|(name, child)| {
                let value = if name == key {
                    self.clone_without_leaf(child, rest, owned)?
                } else {
                    child.clone()
                };
                Some((name.clone(), value))
            })
            .collect();
        (!remaining.is_empty()).then_some(Value::Object(remaining))
    }
}

#[derive(Clone)]
pub(crate) struct ChatWirePaths {
    pub(crate) content: Option<ChatWirePath>,
    pub(crate) summary: Option<ChatWirePath>,
    pub(crate) encrypted: Option<ChatWirePath>,
    pub(crate) tool_signature: Option<ChatWirePath>,
}

#[derive(Default)]
pub(crate) struct MappedChatReasoning<'a> {
    pub(crate) content: Option<&'a str>,
    pub(crate) summary: Option<&'a str>,
    pub(crate) encrypted: Option<&'a str>,
}

impl MappedChatReasoning<'_> {
    pub(crate) fn is_empty(&self) -> bool {
        self.content.is_none() && self.summary.is_none() && self.encrypted.is_none()
    }
}

impl ChatWirePaths {
    pub(crate) fn claims(&self, key: &str) -> bool {
        [&self.content, &self.summary, &self.encrypted]
            .into_iter()
            .flatten()
            .any(|path| path.root() == key)
    }

    pub(crate) fn allows_builtin_reasoning(&self, key: &str) -> bool {
        !self.claims(key)
            && match key {
                "reasoning" | "reasoning_content" => self.content.is_none(),
                "reasoning_opaque" => self.encrypted.is_none(),
                _ => true,
            }
    }

    pub(crate) fn read_reasoning<'a>(
        &self,
        obj: &'a Map<String, Value>,
    ) -> MappedChatReasoning<'a> {
        MappedChatReasoning {
            content: self.content.as_ref().and_then(|p| p.read_nonempty_str(obj)),
            summary: self.summary.as_ref().and_then(|p| p.read_nonempty_str(obj)),
            encrypted: self
                .encrypted
                .as_ref()
                .and_then(|p| p.read_nonempty_str(obj)),
        }
    }

    pub(crate) fn builtin_detail<'a>(&self, detail: &'a Value) -> Option<Cow<'a, Value>> {
        let field = match detail.get("type").and_then(Value::as_str) {
            Some("reasoning.summary") if self.summary.is_some() => return None,
            Some("reasoning.encrypted") if self.encrypted.is_some() => return None,
            Some("reasoning.text") if self.content.is_some() => {
                if self.encrypted.is_some() || !detail.get("signature").is_some_and(is_chat_opaque)
                {
                    return None;
                }
                "text"
            }
            Some("reasoning.text") if self.encrypted.is_some() => {
                if !detail.get("text").is_some_and(is_chat_opaque) {
                    return None;
                }
                "signature"
            }
            _ => return Some(Cow::Borrowed(detail)),
        };
        let object = detail.as_object().expect("typed detail object");
        if !object.contains_key(field) {
            return Some(Cow::Borrowed(detail));
        }
        Some(Cow::Owned(Value::Object(
            object
                .iter()
                .filter(|(key, _)| key.as_str() != field)
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        )))
    }

    pub(crate) fn message_extras<'a>(
        &'a self,
        object: &'a Map<String, Value>,
        known: &'a [&'a str],
    ) -> impl Iterator<Item = (String, Value)> + 'a {
        object
            .iter()
            .filter(|(key, _)| {
                !is_internal_key(key)
                    && (!known.contains(&key.as_str())
                        || (matches!(
                            key.as_str(),
                            "reasoning"
                                | "reasoning_content"
                                | "reasoning_details"
                                | "reasoning_opaque"
                        ) && self.claims(key)))
            })
            .filter_map(|(key, value)| Some((key.clone(), self.clone_message_extra(key, value)?)))
    }

    pub(crate) fn clone_message_extra(&self, key: &str, value: &Value) -> Option<Value> {
        let mut remaining = Cow::Borrowed(value);
        for (path, owned) in [
            (&self.content, Value::is_string as fn(&Value) -> bool),
            (&self.summary, Value::is_string),
            (&self.encrypted, is_chat_opaque),
        ] {
            if let Some(path) = path.as_ref().filter(|path| path.root() == key) {
                remaining = Cow::Owned(path.clone_extra(key, &remaining, owned)?);
            }
        }
        Some(remaining.into_owned())
    }
}
