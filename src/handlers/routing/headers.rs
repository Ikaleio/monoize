use crate::config::ProviderType;
use crate::handlers::MonoizeAttempt;
use crate::urp;
use axum::http::HeaderMap;
use serde_json::{Value, json};

pub(in crate::handlers) fn provider_extra_headers(
    provider_type: ProviderType,
    body: &serde_json::Value,
) -> Vec<(&'static str, &'static str)> {
    match provider_type {
        ProviderType::Messages => {
            let mut headers = vec![("anthropic-version", "2023-06-01")];
            if messages_body_uses_files_api(body) {
                headers.push(("anthropic-beta", "files-api-2025-04-14"));
            }
            if body.pointer("/thinking/display").and_then(Value::as_str) == Some("updates") {
                headers.push(("anthropic-beta", "thinking-display-updates-2026-08-18"));
            }
            if messages_body_uses_inline_tools(body) {
                headers.push(("anthropic-beta", "inline-tools-2026-09-15"));
            }
            if messages_body_uses_mid_conversation_output_config(body) {
                headers.push((
                    "anthropic-beta",
                    "mid-conversation-output-config-2026-07-01",
                ));
            }
            headers
        }
        ProviderType::Replicate => vec![("prefer", "wait=60")],
        _ => Vec::new(),
    }
}

/// PM8/PM8h: reads the downstream `anthropic-version` and every `anthropic-beta` token.
pub(in crate::handlers) fn anthropic_client_headers(
    headers: &HeaderMap,
) -> urp::AnthropicClientHeaders {
    let version = headers
        .get("anthropic-version")
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let mut beta: Vec<String> = Vec::new();
    for value in headers.get_all("anthropic-beta") {
        let Ok(value) = value.to_str() else {
            continue;
        };
        for token in value
            .split(',')
            .map(str::trim)
            .filter(|token| !token.is_empty())
        {
            if !beta.iter().any(|existing| existing == token) {
                beta.push(token.to_string());
            }
        }
    }
    urp::AnthropicClientHeaders { version, beta }
}

const SESSION_CACHE_HEADER_NAMES: &[&str] = &["x-session-affinity", "x-opencode-session"];

fn header_list_contains(headers: &[(String, String)], name: &str) -> bool {
    headers
        .iter()
        .any(|(existing, _)| existing.eq_ignore_ascii_case(name))
}

pub(super) fn extra_session_cache_header_value(
    extra_headers: Option<&std::collections::BTreeMap<String, String>>,
) -> Option<&str> {
    let headers = extra_headers?;
    for name in SESSION_CACHE_HEADER_NAMES {
        if let Some(value) = headers
            .iter()
            .find_map(|(key, value)| key.eq_ignore_ascii_case(name).then_some(value.as_str()))
        {
            return Some(value);
        }
    }
    None
}

/// CM-HDR-1 + CM-AFF-1/1a/2/5: protocol headers first, then the Channel's
/// static `extra_headers`, then the resolved session-cache identifier as
/// `x-session-affinity` and `x-opencode-session` when automatic session
/// affinity is enabled and those names are not already present.
pub(in crate::handlers) fn attempt_extra_headers(
    attempt: &MonoizeAttempt,
    body: &serde_json::Value,
) -> Vec<(String, String)> {
    build_upstream_headers(
        attempt.provider_type,
        body,
        attempt.extra_headers.as_ref(),
        Some(&attempt.client_anthropic_headers),
        resolve_session_affinity_value(attempt, body).as_deref(),
    )
}

pub(in crate::handlers) fn build_upstream_headers(
    provider_type: ProviderType,
    body: &Value,
    extra_headers: Option<&std::collections::BTreeMap<String, String>>,
    client_anthropic_headers: Option<&urp::AnthropicClientHeaders>,
    session_affinity: Option<&str>,
) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = provider_extra_headers(provider_type, body)
        .iter()
        .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
        .collect();
    // PM8/PM8h: downstream anthropic headers reach only Messages upstreams; beta tokens sit
    // between generated and Channel tokens in the merged header.
    if provider_type == ProviderType::Messages
        && let Some(client) = client_anthropic_headers
    {
        if let Some(version) = client.version.as_deref() {
            for (name, value) in &mut out {
                if name.eq_ignore_ascii_case("anthropic-version") {
                    *value = version.to_string();
                }
            }
        }
        if !client.beta.is_empty() {
            out.push(("anthropic-beta".to_string(), client.beta.join(",")));
        }
    }
    if let Some(extras) = extra_headers {
        for (name, value) in extras {
            out.push((name.clone(), value.clone()));
        }
    }
    let mut beta_tokens = Vec::new();
    out.retain(|(name, value)| {
        if provider_type != ProviderType::Messages || !name.eq_ignore_ascii_case("anthropic-beta") {
            return true;
        }
        for token in value
            .split(',')
            .map(str::trim)
            .filter(|token| !token.is_empty())
        {
            if !beta_tokens.iter().any(|existing| existing == token) {
                beta_tokens.push(token.to_string());
            }
        }
        false
    });
    if !beta_tokens.is_empty() {
        out.push(("anthropic-beta".to_string(), beta_tokens.join(",")));
    }
    if let Some(value) = session_affinity {
        for name in SESSION_CACHE_HEADER_NAMES {
            if !header_list_contains(&out, name) {
                out.push(((*name).to_string(), value.to_owned()));
            }
        }
    }
    out
}

/// CM-AFF-1/1a/1b/2 + CM-AFF-4: the single effective session-cache identifier
/// for one attempt. Priority: explicit static `extra_headers` entry
/// (`x-session-affinity` then `x-opencode-session`), then the client header
/// or body conversation identifier, then `prompt_cache_key`, then the
/// decoded-request digest, then encoded-body digest without tools.
pub(in crate::handlers) fn resolve_session_affinity_value(
    attempt: &MonoizeAttempt,
    body: &serde_json::Value,
) -> Option<String> {
    if !attempt.session_affinity_auto {
        return None;
    }
    if let Some(value) = extra_session_cache_header_value(attempt.extra_headers.as_ref()) {
        return Some(value.to_string());
    }
    if let Some(client) = attempt.client_session_id.as_deref() {
        return Some(client.to_string());
    }
    if let Some(key) = encoded_prompt_cache_key(body) {
        return Some(key);
    }
    if let Some(derived) = attempt.derived_session_affinity.as_deref() {
        return Some(derived.to_string());
    }
    derive_session_affinity(body)
}

const SESSION_AFFINITY_MAX_KEY_CHARS: usize = 128;

/// Restrict a raw affinity value to printable ASCII, at most
/// `SESSION_AFFINITY_MAX_KEY_CHARS` characters, after trimming.
pub(in crate::handlers) fn sanitize_session_affinity(raw: &str) -> String {
    // A disk-backed conversation identifier is not itself a valid wire header.
    if crate::payload::has_large_text(raw) {
        return String::new();
    }
    raw.trim()
        .chars()
        .filter(|c| ('\u{20}'..='\u{7e}').contains(c))
        .take(SESSION_AFFINITY_MAX_KEY_CHARS)
        .collect()
}

fn encoded_prompt_cache_key(body: &serde_json::Value) -> Option<String> {
    let key = body.get("prompt_cache_key").and_then(Value::as_str)?;
    let sanitized = sanitize_session_affinity(key);
    (!sanitized.is_empty()).then_some(sanitized)
}

struct Sha256Writer(sha2::Sha256);

impl std::io::Write for Sha256Writer {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        use sha2::Digest;
        self.0.update(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn session_affinity_digest_serializable(payload: &impl serde::Serialize) -> Option<String> {
    use sha2::Digest;
    use std::io::Write;

    let mut writer = std::io::BufWriter::with_capacity(4096, Sha256Writer(sha2::Sha256::new()));
    serde_json::to_writer(&mut writer, payload).ok()?;
    writer.flush().ok()?;
    let sha = writer.into_inner().ok()?.0;
    let digest = sha.finalize();
    let prefix = u64::from_be_bytes([
        digest[0], digest[1], digest[2], digest[3], digest[4], digest[5], digest[6], digest[7],
    ]);
    Some(format!("mono-{prefix:016x}"))
}

fn session_affinity_digest(payload: &Value) -> Option<String> {
    session_affinity_digest_serializable(payload)
}

#[derive(serde::Serialize)]
#[serde(untagged)]
enum BorrowedSessionHeadNode<'a> {
    Text {
        content: &'a str,
        role: urp::OrdinaryRole,
        t: &'static str,
    },
    Refusal {
        content: &'a str,
        t: &'static str,
    },
    Reasoning {
        content: &'a Option<String>,
        t: &'static str,
    },
    ToolCall {
        arguments: &'a str,
        name: &'a str,
        t: &'static str,
    },
    Envelope {
        t: &'static str,
    },
    Value(Value),
}

fn borrowed_session_head_node(node: &urp::Node) -> BorrowedSessionHeadNode<'_> {
    // Field order matches serde_json::Map's alphabetical BTreeMap order so the
    // streamed SHA-256 digest is byte-for-byte identical to serializing `Value`.
    match node {
        urp::Node::Text { role, content, .. } => BorrowedSessionHeadNode::Text {
            content,
            role: *role,
            t: "text",
        },
        urp::Node::Refusal { content, .. } => BorrowedSessionHeadNode::Refusal {
            content,
            t: "refusal",
        },
        urp::Node::Reasoning { content, .. } => BorrowedSessionHeadNode::Reasoning {
            content,
            t: "reasoning",
        },
        urp::Node::ToolCall {
            name, arguments, ..
        } => BorrowedSessionHeadNode::ToolCall {
            arguments,
            name,
            t: "tool_call",
        },
        urp::Node::NextDownstreamEnvelopeExtra { .. } => {
            BorrowedSessionHeadNode::Envelope { t: "envelope" }
        }
        other => BorrowedSessionHeadNode::Value(canonical_session_head_node(other)),
    }
}

fn canonical_session_head_node(node: &urp::Node) -> Value {
    match node {
        urp::Node::Text { role, content, .. } => json!({
            "t": "text",
            "role": role,
            "content": content,
        }),
        urp::Node::Image { role, source, .. } => json!({
            "t": "image",
            "role": role,
            "source": source,
        }),
        urp::Node::Audio { role, source, .. } => json!({
            "t": "audio",
            "role": role,
            "source": source,
        }),
        urp::Node::File { role, source, .. } => json!({
            "t": "file",
            "role": role,
            "source": source,
        }),
        urp::Node::Refusal { content, .. } => json!({
            "t": "refusal",
            "content": content,
        }),
        urp::Node::Reasoning { content, .. } => json!({
            "t": "reasoning",
            "content": content,
        }),
        urp::Node::ToolCall {
            name, arguments, ..
        } => json!({
            "t": "tool_call",
            "name": name,
            "arguments": arguments,
        }),
        urp::Node::ToolResult {
            call_id,
            is_error,
            content,
            ..
        } => json!({
            "t": "tool_result",
            "call_id": call_id,
            "is_error": is_error,
            "content": content,
        }),
        urp::Node::ProviderItem {
            role,
            item_type,
            body,
            ..
        } => json!({
            "t": "provider",
            "role": role,
            "item_type": item_type,
            "body": body,
        }),
        urp::Node::NextDownstreamEnvelopeExtra { .. } => json!({ "t": "envelope" }),
    }
}

/// CM-AFF-2 rule 2 over the decoded request: instructions plus the first two
/// input nodes, with ids/extra_body/tools omitted.
pub(in crate::handlers) fn derive_session_affinity_from_urp(req: &urp::UrpRequest) -> String {
    #[derive(serde::Serialize)]
    struct Payload<'a> {
        head: Vec<BorrowedSessionHeadNode<'a>>,
        instructions: Vec<BorrowedSessionHeadNode<'a>>,
    }
    let head = req
        .input
        .iter()
        .take(2)
        .map(borrowed_session_head_node)
        .collect();
    let instructions = req
        .input
        .iter()
        .filter(|node| {
            matches!(
                node,
                urp::Node::Text { extra_body, .. }
                    if extra_body
                        .get(urp::RESPONSES_INSTRUCTION_NODE_EXTRA_KEY)
                        .and_then(Value::as_bool)
                        == Some(true)
            )
        })
        .map(borrowed_session_head_node)
        .collect();
    session_affinity_digest_serializable(&Payload { head, instructions })
        .expect("session affinity payload is serializable")
}

/// CM-AFF-2 encoded-body fallback: conversation head without `tools`.
pub(in crate::handlers) fn derive_session_affinity(body: &serde_json::Value) -> Option<String> {
    if let Some(key) = encoded_prompt_cache_key(body) {
        return Some(key);
    }

    let head: Option<Value> = ["messages", "input"].iter().find_map(|field| {
        let items = body.get(*field)?.as_array()?;
        if items.is_empty() {
            return None;
        }
        Some(Value::Array(items.iter().take(2).cloned().collect()))
    });

    let payload = serde_json::json!({
        "head": head.unwrap_or(Value::Null),
        "instructions": body.get("instructions").cloned().unwrap_or(Value::Null),
        "system": body.get("system").cloned().unwrap_or(Value::Null),
    });
    session_affinity_digest(&payload)
}

fn messages_body_uses_files_api(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Object(obj) => {
            let block_type = obj.get("type").and_then(serde_json::Value::as_str);
            let direct_container_upload = block_type == Some("container_upload")
                && obj
                    .get("file_id")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|file_id| !file_id.is_empty());
            let nested_file_source = matches!(block_type, Some("image" | "document"))
                && obj
                    .get("source")
                    .and_then(serde_json::Value::as_object)
                    .is_some_and(|source| {
                        source.get("type").and_then(serde_json::Value::as_str) == Some("file")
                            && source
                                .get("file_id")
                                .and_then(serde_json::Value::as_str)
                                .is_some_and(|file_id| !file_id.is_empty())
                    });
            direct_container_upload
                || nested_file_source
                || obj.values().any(messages_body_uses_files_api)
        }
        serde_json::Value::Array(values) => values.iter().any(messages_body_uses_files_api),
        _ => false,
    }
}

/// `tool_addition` / `tool_removal` are only legal system content when the
/// inline-tools beta is present. Without it Anthropic drops the block and
/// rejects the message as empty system content.
fn messages_body_uses_inline_tools(body: &serde_json::Value) -> bool {
    body.get("messages")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|messages| {
            messages.iter().any(|message| {
                message
                    .get("content")
                    .and_then(serde_json::Value::as_array)
                    .is_some_and(|blocks| {
                        blocks.iter().any(|block| {
                            matches!(
                                block.get("type").and_then(serde_json::Value::as_str),
                                Some("tool_addition" | "tool_removal")
                            )
                        })
                    })
            })
        })
}

/// A mid-conversation system message that only sets `output_config` has an
/// empty `content` array. Anthropic accepts that only with this beta; otherwise
/// it returns "system content must contain at least one block".
fn messages_body_uses_mid_conversation_output_config(body: &serde_json::Value) -> bool {
    body.get("messages")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|messages| {
            messages.iter().any(|message| {
                message.get("role").and_then(serde_json::Value::as_str) == Some("system")
                    && message.get("output_config").is_some()
            })
        })
}

#[cfg(test)]
mod messages_beta_header_tests {
    use super::provider_extra_headers;
    use crate::config::ProviderType;

    fn beta_tokens(body: serde_json::Value) -> Vec<&'static str> {
        provider_extra_headers(ProviderType::Messages, &body)
            .into_iter()
            .filter(|(name, _)| *name == "anthropic-beta")
            .map(|(_, value)| value)
            .collect()
    }

    #[test]
    fn inline_tool_change_adds_beta_header() {
        let tokens = beta_tokens(serde_json::json!({
            "model": "claude-opus-5-5",
            "messages": [{
                "role": "system",
                "content": [{
                    "type": "tool_removal",
                    "tool": {"type": "tool_reference", "name": "ops_discover_tools"}
                }]
            }]
        }));
        assert!(tokens.contains(&"inline-tools-2026-09-15"));
        assert!(!tokens.contains(&"mid-conversation-output-config-2026-07-01"));
    }

    #[test]
    fn effort_only_system_message_adds_output_config_beta() {
        let tokens = beta_tokens(serde_json::json!({
            "messages": [{
                "role": "system",
                "content": [],
                "output_config": {"effort": "medium"}
            }],
            "output_config": {"effort": "high"}
        }));
        assert!(tokens.contains(&"mid-conversation-output-config-2026-07-01"));
        assert!(!tokens.contains(&"inline-tools-2026-09-15"));
    }

    #[test]
    fn top_level_output_config_does_not_add_mid_conversation_beta() {
        let tokens = beta_tokens(serde_json::json!({
            "messages": [{"role": "user", "content": "hi"}],
            "output_config": {"effort": "high"}
        }));
        assert!(!tokens.contains(&"mid-conversation-output-config-2026-07-01"));
        assert!(!tokens.contains(&"inline-tools-2026-09-15"));
    }
}
