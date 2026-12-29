//! What keeps a conversation on one channel, where its prompt is cached.

use super::*;
use crate::urp::{Request, Role};
use std::hash::Hash;
use xxhash_rust::xxh3::Xxh3Default;

/// Members that name one conversation, the most telling first.
const SESSION_KEYS: &[&str] = &[
    "session_id",
    "session",
    "conversation_id",
    "conversation",
    "thread_id",
    "thread",
];

/// Identifiers in the body of a request. Only some of them are typed, because each vendor has a
/// name of its own.
struct Identifiers<'a> {
    request: &'a Request,
    unknown: Vec<(String, &'a Value)>,
}

impl<'a> Identifiers<'a> {
    fn of(request: &'a Request) -> Self {
        let native = request.native.as_ref();
        Self {
            request,
            unknown: native.map(|native| native.unknown()).unwrap_or_default(),
        }
    }

    fn get(&self, key: &str) -> Option<String> {
        let typed = match key {
            "session_id" => self.request.session_id(),
            "prompt_cache_key" => self.request.cache.key.as_deref(),
            "user" => self.request.user.as_deref(),
            _ => None,
        };
        let untyped = || {
            let (_, value) = self.unknown.iter().find(|(path, _)| path == key)?;
            identifier(value)
        };
        typed.and_then(filled).or_else(untyped)
    }

    fn metadata(&self, key: &str) -> Option<String> {
        self.request.metadata.get(key).and_then(identifier)
    }
}

fn filled(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn identifier(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => filled(text),
        Value::Number(number) if !number.is_f64() => Some(number.to_string()),
        _ => None,
    }
}

/// CM-AFF-1b: the bare identifier of the conversation, so that the same one in a header matches.
pub(in crate::handlers) fn stable_session_affinity_raw(request: &Request) -> Option<String> {
    let ids = Identifiers::of(request);
    let session = || SESSION_KEYS.iter().find_map(|key| ids.get(key));
    let in_metadata = || SESSION_KEYS.iter().find_map(|key| ids.metadata(key));
    let weaker = || {
        ["prompt_cache_key", "user_id"]
            .iter()
            .find_map(|key| ids.get(key).or_else(|| ids.metadata(key)))
    };
    session()
        .or_else(in_metadata)
        .or_else(weaker)
        .or_else(|| ids.get("user"))
}

/// The identifier with its name, as the key of a channel binding. `session` comes from a header.
pub(super) fn stable_affinity_field(request: &Request, session: Option<&str>) -> Option<String> {
    if let Some(id) = request.history.previous_id.as_deref().and_then(filled) {
        return Some(format!("previous_response_id:{id}"));
    }
    let ids = Identifiers::of(request);
    let find = |keys: &[&str]| {
        let in_body = keys
            .iter()
            .find_map(|key| Some(format!("{key}:{}", ids.get(key)?)));
        in_body.or_else(|| {
            keys.iter()
                .find_map(|key| Some(format!("metadata.{key}:{}", ids.metadata(key)?)))
        })
    };
    // One end user can hold many conversations, which would then all share a channel.
    find(SESSION_KEYS)
        .or_else(|| Some(format!("session_id:{}", session?)))
        .or_else(|| find(&["prompt_cache_key"]))
        .or_else(|| find(&["user_id", "user"]))
}

pub(crate) fn short_xxh3_hex(input: &str) -> String {
    format!("{:016x}", xxhash_rust::xxh3::xxh3_64(input.as_bytes()))
}

/// How a conversation begins, up to its first user message. That never changes from the first turn
/// on, and a branch that got an identifier of its own still has it. `None` for a request that only
/// adds to a stored response.
///
/// Cache markers and native spelling stay out: clients move the markers from turn to turn.
pub(super) fn affinity_opening(request: &Request) -> Option<String> {
    if request.history.previous_id.is_some() {
        return None;
    }
    let nodes = &request.input.nodes;
    let first = nodes.iter().position(|node| node.role == Role::User);
    let end = first.map_or(nodes.len(), |first| {
        let message = nodes[first].msg;
        let parts = nodes[first + 1..].iter();
        first
            + 1
            + parts
                .take_while(|node| message.is_some() && node.msg == message)
                .count()
    });
    let mut hasher = Xxh3Default::new();
    for node in &nodes[..end] {
        (&node.role, &node.kind).hash(&mut hasher);
    }
    Some(format!("{:016x}", hasher.digest()))
}
