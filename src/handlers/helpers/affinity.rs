use super::*;
use canonical::canonical_affinity_node;
use serde::Serializer;
use xxhash_rust::xxh3::Xxh3Default;

mod canonical;

fn affinity_value_from_json(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            value
                .as_i64()
                .map(|v| v.to_string())
                .or_else(|| value.as_u64().map(|v| v.to_string()))
        })
}

/// CM-AFF-1b: raw conversation identifier from the decoded request body.
/// Returns the identifier string itself so a header uuid and a body uuid match.
pub(in crate::handlers) fn stable_session_affinity_raw(req: &urp::UrpRequest) -> Option<String> {
    const SESSION_KEYS: &[&str] = &[
        "session_id",
        "session",
        "conversation_id",
        "conversation",
        "thread_id",
        "thread",
    ];
    for key in SESSION_KEYS {
        if let Some(value) = req.extra_body.get(*key).and_then(affinity_value_from_json) {
            return Some(value);
        }
    }
    let metadata = req.extra_body.get("metadata").and_then(Value::as_object);
    if let Some(metadata) = metadata {
        for key in SESSION_KEYS {
            if let Some(value) = metadata.get(*key).and_then(affinity_value_from_json) {
                return Some(value);
            }
        }
    }
    for key in ["prompt_cache_key", "user_id"] {
        if let Some(value) = req.extra_body.get(key).and_then(affinity_value_from_json) {
            return Some(value);
        }
        if let Some(value) = metadata
            .and_then(|m| m.get(key))
            .and_then(affinity_value_from_json)
        {
            return Some(value);
        }
    }
    req.user
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

pub(super) fn stable_affinity_field(req: &urp::UrpRequest) -> Option<String> {
    if let Some(previous_response_id) = req
        .extra_body
        .get("previous_response_id")
        .and_then(affinity_value_from_json)
    {
        return Some(format!("previous_response_id:{previous_response_id}"));
    }
    if let Some(user) = req.user.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        return Some(format!("user:{user}"));
    }
    const KEYS: &[&str] = &[
        "session_id",
        "session",
        "conversation_id",
        "conversation",
        "thread_id",
        "thread",
        "prompt_cache_key",
        "user_id",
        "user",
    ];
    for key in KEYS {
        if let Some(value) = req.extra_body.get(*key).and_then(affinity_value_from_json) {
            return Some(format!("{key}:{value}"));
        }
    }
    if let Some(metadata) = req.extra_body.get("metadata").and_then(Value::as_object) {
        for key in KEYS {
            if let Some(value) = metadata.get(*key).and_then(affinity_value_from_json) {
                return Some(format!("metadata.{key}:{value}"));
            }
        }
    }
    None
}

pub(crate) fn short_xxh3_hex(input: &str) -> String {
    format!("{:016x}", xxhash_rust::xxh3::xxh3_64(input.as_bytes()))
}

const AFFINITY_PREFIX_NODE_LIMIT: usize = 8;

pub(super) fn affinity_prefix_hash(req: &urp::UrpRequest) -> String {
    // Bound the prefix by nodes, not bytes: a long shared instruction can precede the user input.
    let prefix = req.input.iter().take(AFFINITY_PREFIX_NODE_LIMIT);
    let mut hasher = Xxh3Default::new();
    serde_json::Serializer::new(&mut hasher)
        .collect_seq(prefix.map(canonical_affinity_node))
        .expect("canonical affinity nodes are JSON serializable");
    format!("{:016x}", hasher.digest())
}
