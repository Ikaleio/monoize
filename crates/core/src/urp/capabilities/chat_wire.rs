use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use std::ops::Range;
use std::sync::Arc;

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

    /// Removes the text at this path. Anything else stays.
    pub(crate) fn take_text(&self, obj: &mut Map<String, Value>) -> Option<String> {
        let (last, parents) = self.0.segments.split_last()?;
        let mut obj = obj;
        for parent in parents {
            obj = obj.get_mut(&self.0.wire[parent.clone()])?.as_object_mut()?;
        }
        let key = &self.0.wire[last.clone()];
        if !obj.get(key)?.is_string() {
            return None;
        }
        match obj.shift_remove(key)? {
            Value::String(text) => Some(text),
            _ => None,
        }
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
}

#[derive(Clone)]
pub(crate) struct ChatWirePaths {
    pub(crate) content: Option<ChatWirePath>,
    pub(crate) summary: Option<ChatWirePath>,
    pub(crate) encrypted: Option<ChatWirePath>,
    pub(crate) tool_signature: Option<ChatWirePath>,
}
