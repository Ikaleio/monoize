//! Read downstream turn metadata once. Session identifiers are for log correlation only.
use crate::monoize_routing::redirects::RequestKind;
use axum::http::HeaderMap;
use serde_json::{Map, Value};
use std::borrow::Cow;

const MAX_IDS: usize = 8;
const MAX_METADATA: usize = 4096;

pub fn normalize(id: &str) -> Option<String> {
    let id = id.trim();
    if !(1..=256).contains(&id.len())
        || id
            .get(..3)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("sk-"))
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._:+~=/@-".contains(&c))
    {
        return None;
    }
    Some(if id.len() == 36 && uuid::Uuid::try_parse(id).is_ok() {
        id.to_ascii_lowercase()
    } else {
        id.to_owned()
    })
}

fn object(value: &Value) -> Option<Cow<'_, Map<String, Value>>> {
    if let Some(map) = value.as_object() {
        return Some(Cow::Borrowed(map));
    }
    let text = value.as_str()?;
    if text.len() > MAX_METADATA || !text.trim_start().starts_with('{') {
        return None;
    }
    serde_json::from_str(text).ok().map(Cow::Owned)
}

pub(crate) struct Hints {
    pub ids: Vec<String>,
    pub responses_kind: Option<RequestKind>,
}

pub(crate) fn collect(headers: &HeaderMap, body: Option<&Map<String, Value>>) -> Hints {
    let mut ids = Vec::new();
    let mut add = |value: &str| {
        if ids.len() < MAX_IDS
            && let Some(id) = normalize(value)
            && !ids.contains(&id)
        {
            ids.push(id);
        }
    };
    for name in [
        "x-claude-code-session-id",
        "x-opencode-session",
        "x-session-affinity",
        "x-session-id",
        "x-client-session-id",
        "x-codex-session-id",
        "x-pi-session-id",
        "x-omp-session-id",
        "x-opencode-session-id",
        "session-id",
        "session_id",
        "thread-id",
        "thread_id",
        "conversation-id",
        "conversation_id",
        "x-conversation-id",
    ] {
        for value in headers.get_all(name) {
            if let Ok(text) = value.to_str() {
                add(text);
            }
        }
    }
    let metadata = body.and_then(|b| b.get("metadata")).and_then(object);
    let client = body.and_then(|b| b.get("client_metadata")).and_then(object);
    if let Some(user) = metadata.as_ref().and_then(|m| m.get("user_id")) {
        if let Some(identity) = object(user) {
            if let Some(id) = identity.get("session_id").and_then(Value::as_str) {
                add(id);
            }
        } else if let Some(text) = user.as_str().filter(|s| s.len() <= MAX_METADATA)
            && text.starts_with("user_")
            && text.contains("_account_")
            && let Some((_, id)) = text.rsplit_once("_session_")
        {
            add(id);
        }
    }
    let header_turn = headers
        .get("x-codex-turn-metadata")
        .filter(|v| v.len() <= MAX_METADATA)
        .and_then(|v| serde_json::from_slice::<Map<String, Value>>(v.as_bytes()).ok());
    let client_turn = client
        .as_ref()
        .and_then(|m| m.get("x-codex-turn-metadata"))
        .and_then(object);
    for source in [
        body,
        metadata.as_deref(),
        client.as_deref(),
        header_turn.as_ref(),
        client_turn.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        for key in [
            "session_id",
            "sessionId",
            "thread_id",
            "threadId",
            "conversation_id",
            "conversationId",
        ] {
            if let Some(id) = source.get(key).and_then(Value::as_str) {
                add(id);
            }
        }
        // Free-form cache keys are not session identifiers.
        if let Some(id) = source.get("prompt_cache_key").and_then(Value::as_str)
            && (uuid::Uuid::try_parse(id).is_ok()
                || ["ses_", "session_", "pi_", "pi-", "omp_", "omp-"]
                    .iter()
                    .any(|prefix| id.starts_with(prefix)))
        {
            add(id);
        }
    }
    // WebSocket metadata belongs to one turn, not the lifetime of the connection.
    let turn = client_turn.as_deref().or(header_turn.as_ref());
    let responses_kind = match turn.and_then(|t| t.get("thread_source")?.as_str()) {
        Some("thread_title") => Some(RequestKind::Title),
        Some("subagent") => Some(RequestKind::Subagent),
        _ if headers
            .get("x-openai-subagent")
            .is_some_and(|v| v == "collab_spawn") =>
        {
            Some(RequestKind::Subagent)
        }
        _ => None,
    };
    Hints {
        ids,
        responses_kind,
    }
}
