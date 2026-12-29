//! Tests that a codec reads and writes what it claims to.

use crate::urp::{Native, Transcript};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Members that a decoder left in the layout although a typed field can hold them. `typed` lists
/// the native paths that the decoder has to take, with `*` for any key or index.
pub fn untaken(native: &Native, typed: &[&str]) -> Vec<String> {
    let taken = |path: &str| {
        typed.iter().any(|pattern| {
            let mut path = path.split('.');
            pattern
                .split('.')
                .all(|name| path.next().is_some_and(|key| name == "*" || name == key))
        })
    };
    native
        .unknown()
        .into_iter()
        .filter(|(path, _)| taken(path))
        .map(|(path, _)| format!("{path}: was not taken"))
        .collect()
}

/// Changes and deletes every typed value on its own. The wire has to change with it, and the old
/// value has to leave the wire. `unwritten` lists the URP paths, with `*` for any key or index,
/// that the protocol has no place for.
///
/// It also reports a copy that a provider made on purpose, such as the words of a Gemini
/// `audioTranscription`. The codec has to take that copy too, or drop it after an edit.
pub fn edits<T: Serialize + DeserializeOwned>(
    typed: &T,
    encode: impl Fn(&T) -> Value,
    unwritten: &[&str],
) -> Vec<String> {
    let tree = json!(typed);
    let before = encode(typed).to_string();
    let mut paths = Vec::new();
    leaves(&tree, &mut Vec::new(), &mut paths);
    paths.retain(|path| !unwritten.iter().any(|pattern| matches_path(pattern, path)));

    let mut problems = Vec::new();
    for path in paths {
        let name = path.join(".");
        for (action, new) in [("change", true), ("deletion", false)] {
            let mut edited = tree.clone();
            let old = edit(&mut edited, &path, new);
            // Some edits make no valid value, and some only spell out a default.
            let Ok(value) = serde_json::from_value::<T>(edited) else {
                continue;
            };
            if json!(value) == tree {
                continue;
            }
            let after = encode(&value).to_string();
            if after == before {
                problems.push(format!("{name}: its {action} does not reach the wire"));
            } else if let Some(Value::String(old)) = old
                && survives(&old, &before, &after, is_content(&path).then_some(&value))
            {
                problems.push(format!("{name}: the old value survives its {action}"));
            }
        }
    }
    problems
}

/// Compares two readings of one output, such as a stream and the complete response.
pub fn same_nodes(left: &Transcript, right: &Transcript) -> Vec<String> {
    let (left, right) = (sequence(left), sequence(right));
    let mut problems = Vec::new();
    if left.len() != right.len() {
        problems.push(format!("nodes: {} against {}", left.len(), right.len()));
    }
    for (index, (left, right)) in left.iter().zip(&right).enumerate() {
        if left != right {
            problems.push(format!("nodes.{index}: {left} against {right}"));
        }
    }
    problems
}

/// A value without its layouts.
pub(super) fn bare(value: &impl Serialize) -> Value {
    fn strip(value: &mut Value) {
        match value {
            Value::Object(object) => {
                object.shift_remove("native");
                object.values_mut().for_each(strip);
            }
            Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    let mut value = json!(value);
    strip(&mut value);
    value
}

/// The nodes without their ids, and with messages numbered by first appearance.
fn sequence(transcript: &Transcript) -> Vec<Value> {
    let mut messages = BTreeMap::new();
    let nodes = transcript.nodes.iter().map(|node| {
        let mut value = bare(node);
        value["id"].take();
        if let Some(id) = node.msg {
            let next = messages.len();
            value["msg"] = json!(messages.entry(id).or_insert(next));
        }
        value
    });
    nodes.collect()
}

fn leaves(value: &Value, path: &mut Vec<String>, found: &mut Vec<Vec<String>>) {
    let mut descend = |key: String, value: &Value| {
        path.push(key);
        leaves(value, path, found);
        path.pop();
    };
    match value {
        Value::Object(object) => {
            for (key, value) in object {
                if !matches!(key.as_str(), "native" | "msg" | "place") {
                    descend(key.clone(), value);
                }
            }
        }
        Value::Array(items) => {
            for (index, value) in items.iter().enumerate() {
                descend(index.to_string(), value);
            }
        }
        Value::Null => {}
        _ => found.push(path.clone()),
    }
}

/// Changes or removes the value at `path`, and returns the old one.
fn edit(tree: &mut Value, path: &[String], change: bool) -> Option<Value> {
    let (last, parents) = path.split_last()?;
    let parent = parents.iter().try_fold(tree, |value, key| match value {
        Value::Object(object) => object.get_mut(key),
        Value::Array(items) => items.get_mut(key.parse::<usize>().ok()?),
        _ => None,
    })?;
    if change {
        let slot = match parent {
            Value::Object(object) => object.get_mut(last)?,
            Value::Array(items) => items.get_mut(last.parse::<usize>().ok()?)?,
            _ => return None,
        };
        let new = match slot {
            Value::Bool(value) => json!(!*value),
            Value::Number(number) => json!(number.as_u64().map_or(1, |number| number + 1)),
            _ => json!("QUJD"),
        };
        return Some(std::mem::replace(slot, new));
    }
    match parent {
        Value::Object(object) => object.shift_remove(last),
        Value::Array(items) => Some(items.remove(last.parse().ok()?)),
        _ => None,
    }
}

fn matches_path(pattern: &str, path: &[String]) -> bool {
    pattern.split('.').count() == path.len()
        && pattern
            .split('.')
            .zip(path)
            .all(|(name, key)| name == "*" || name == key)
}

/// Whether the wire still holds a value that was edited away. A name may occur in unknown members
/// too, so only its count can tell. Content may not: once no typed field of `content` holds it, the
/// wire must not either.
fn survives(old: &str, before: &str, after: &str, content: Option<&impl Serialize>) -> bool {
    let (sent, left) = (count(before, old), count(after, old));
    // Shorter values turn up by accident.
    old.len() >= 8
        && sent > 0
        && left > 0
        && (left >= sent
            || content.is_some_and(|edited| count(&bare(edited).to_string(), old) == 0))
}

/// Whether a URP path holds words, media or sealed state, and not a name.
fn is_content(path: &[String]) -> bool {
    path.last().is_some_and(|key| {
        matches!(
            key.as_str(),
            "text" | "arguments" | "data" | "value" | "transcript" | "summary"
        )
    })
}

/// How often the wire holds a value, as a string or, for the arguments of a call, as JSON.
fn count(text: &str, value: &str) -> usize {
    let quoted = json!(value).to_string();
    let quoted = &quoted[1..quoted.len() - 1];
    let raw = (quoted != value).then(|| text.matches(value).count());
    text.matches(quoted).count() + raw.unwrap_or(0)
}
