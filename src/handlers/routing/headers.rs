use crate::config::ProviderType;
use crate::handlers::MonoizeAttempt;
use crate::monoize_routing::{ResponsesDialect, ResponsesTransport};
use crate::upstream::connection_nominates;
use crate::urp;
use axum::http::{HeaderMap, HeaderName};
use serde_json::{Value, json};
use std::io::{self, Write};

// Only protocol metadata belongs here. Authentication, content framing and
// WebSocket negotiation are owned by the Channel and the outgoing transport.
fn client_wire_header(provider_type: ProviderType, name: &str) -> bool {
    if name == "x-client-request-id" {
        return true;
    }
    match provider_type {
        ProviderType::Responses => matches!(
            name,
            "accept"
                | "user-agent"
                | "openai-beta"
                | "originator"
                | "version"
                | "chatgpt-account-id"
                | "session-id"
                | "thread-id"
                | "x-codex-beta-features"
                | "x-codex-exclude"
                | "x-codex-exclude-stream-fields"
                | "x-codex-guardian"
                | "x-codex-installation-id"
                | "x-codex-parent-thread-id"
                | "x-codex-routing-hint"
                | "x-codex-turn-metadata"
                | "x-codex-turn-state"
                | "x-codex-window-id"
                | "x-openai-internal-codex-residency"
                | "x-openai-internal-codex-responses-lite"
                | "x-openai-memgen-request"
                | "x-openai-subagent"
                | "x-responsesapi-include-timing-metrics"
        ),
        // Version and beta are merged separately with the generated features.
        ProviderType::Messages => {
            matches!(
                name,
                "accept"
                    | "user-agent"
                    | "anthropic-dangerous-direct-browser-access"
                    | "anthropic-dispatch-id"
                    | "anthropic-usage-limit"
                    | "anthropic-user-profile-id"
                    | "anthropic-workspace-id"
                    | "x-app"
                    | "x-is-refusal-fallback"
            ) || name.starts_with("x-claude-code-")
                || name.starts_with("x-cc-")
                || name.starts_with("x-stainless-")
                || (name.starts_with("anthropic-") && name.ends_with("-extension"))
        }
        // Anthropic's OpenAI-compatible Chat endpoint also accepts workspace selection.
        ProviderType::ChatCompletion => name == "anthropic-workspace-id",
        _ => false,
    }
}

pub(super) fn client_wire_headers(
    provider_type: ProviderType,
    headers: &HeaderMap,
) -> Vec<(HeaderName, String)> {
    let mut out = Vec::new();
    for name in headers.keys() {
        if !client_wire_header(provider_type, name.as_str())
            || connection_nominates(headers, name.as_str())
        {
            continue;
        }
        let all = headers.get_all(name);
        let mut values = all.iter().filter_map(|v| v.to_str().ok());
        if name == "openai-beta" {
            let mut beta = Vec::new();
            for value in values {
                append_beta_tokens(&mut beta, value);
            }
            if !beta.is_empty() {
                out.push((name.clone(), beta.join(",")));
            }
        } else if let Some(first) = values.next() {
            // An empty exclusion list explicitly opts back into all fields.
            if first.trim().is_empty()
                && !matches!(
                    name.as_str(),
                    "x-codex-exclude" | "x-codex-exclude-stream-fields"
                )
            {
                continue;
            }
            let mut value = first.to_owned();
            if name == "accept" {
                for more in values {
                    value.push_str(", ");
                    value.push_str(more);
                }
            }
            out.push((name.clone(), value));
        }
    }
    out
}

fn append_beta_tokens(tokens: &mut Vec<String>, value: &str) {
    for token in value.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if !tokens.iter().any(|existing| existing == token) {
            tokens.push(token.to_owned());
        }
    }
}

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
        .filter(|_| !connection_nominates(headers, "anthropic-version"))
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let mut beta: Vec<String> = Vec::new();
    if !connection_nominates(headers, "anthropic-beta") {
        for value in headers.get_all("anthropic-beta") {
            if let Ok(value) = value.to_str() {
                append_beta_tokens(&mut beta, value);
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
    attempt_headers_with_affinity(
        attempt,
        body,
        resolve_session_affinity_value(attempt, body).as_deref(),
    )
}

pub(in crate::handlers) fn attempt_headers_with_affinity(
    attempt: &MonoizeAttempt,
    body: &Value,
    affinity: Option<&str>,
) -> Vec<(String, String)> {
    let mut out = build_upstream_headers(
        attempt.provider_type,
        body,
        attempt.extra_headers.as_ref(),
        Some(&attempt.client_anthropic_headers),
        affinity,
    );
    if let Some(wire) = attempt.client_wire()
        && (!wire.codex || attempt.responses.dialect == ResponsesDialect::Codex)
    {
        for (name, value) in &wire.headers {
            let name = name.as_str();
            if !header_list_contains(&out, name) {
                out.push((name.to_owned(), value.clone()));
            } else if name == "openai-beta" {
                let mut tokens = Vec::new();
                append_beta_tokens(&mut tokens, value);
                out.retain(|(configured, value)| {
                    if !configured.eq_ignore_ascii_case(name) {
                        return true;
                    }
                    append_beta_tokens(&mut tokens, value);
                    false
                });
                out.push((name.to_owned(), tokens.join(",")));
            }
        }
    }
    // Only the Codex dialect needs implicit WS negotiation. HTTP fallback
    // strips this token without discarding unrelated Responses betas.
    if attempt.provider_type == ProviderType::Responses
        && attempt.responses.dialect == ResponsesDialect::Codex
        && attempt.responses.transport != ResponsesTransport::Http
    {
        ensure_responses_ws_beta(&mut out);
    }
    out
}

fn ensure_responses_ws_beta(out: &mut Vec<(String, String)>) {
    let (beta_name, beta_token) = crate::upstream_websocket::responses_ws_beta_header();
    let has_ws_token = out.iter().any(|(name, value)| {
        name.eq_ignore_ascii_case(&beta_name)
            && value
                .split(',')
                .any(|token| token.trim().starts_with("responses_websockets="))
    });
    if has_ws_token {
        return;
    }
    let mut tokens = Vec::new();
    out.retain(|(name, value)| {
        if !name.eq_ignore_ascii_case(&beta_name) {
            return true;
        }
        append_beta_tokens(&mut tokens, value);
        false
    });
    append_beta_tokens(&mut tokens, &beta_token);
    out.push((beta_name, tokens.join(",")));
}

/// Drops a forwarded client `Accept` header when Monoize flips the upstream
/// `stream` mode (e.g. non-stream -> Codex SSE, or stream -> buffered JSON),
/// preserving any `Accept` explicitly configured on the Channel.
pub(in crate::handlers) fn strip_client_wire_accept(
    attempt: &MonoizeAttempt,
    headers: &mut Vec<(String, String)>,
) {
    let channel_sets_accept = attempt.extra_headers.as_ref().is_some_and(|extras| {
        extras
            .keys()
            .any(|name| name.eq_ignore_ascii_case("accept"))
    });
    if !channel_sets_accept {
        headers.retain(|(name, _)| !name.eq_ignore_ascii_case("accept"));
    }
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
    // Preserve the native client's token order; generated and Channel features
    // supplement it without moving duplicates to the front.
    let mut beta_tokens = Vec::new();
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
        beta_tokens.clone_from(&client.beta);
        // Earlier Claude Code betas already enable these capabilities.
        out.retain(|(name, value)| {
            let equivalent = match value.as_str() {
                "inline-tools-2026-09-15" => "mid-conversation-tool-changes-2026-07-01",
                "mid-conversation-output-config-2026-07-01" => "per-turn-control-2026-07-01",
                _ => return true,
            };
            name != "anthropic-beta" || !client.beta.iter().any(|token| token == equivalent)
        });
    }
    if let Some(extras) = extra_headers {
        for (name, value) in extras {
            // Version is a singleton, not a comma-separated feature list.
            if provider_type == ProviderType::Messages
                && name.eq_ignore_ascii_case("anthropic-version")
            {
                out.retain(|(existing, _)| !existing.eq_ignore_ascii_case(name));
            }
            out.push((name.clone(), value.clone()));
        }
    }
    out.retain(|(name, value)| {
        if provider_type != ProviderType::Messages || !name.eq_ignore_ascii_case("anthropic-beta") {
            return true;
        }
        append_beta_tokens(&mut beta_tokens, value);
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

/// Hashes the JSON emitted by `write`. Writers emit objects with sorted keys,
/// so the identifier is independent of map insertion order and matches the
/// bytes produced before `serde_json` preserved insertion order.
fn session_affinity_digest(
    write: impl FnOnce(&mut io::BufWriter<Sha256Writer>) -> io::Result<()>,
) -> Option<String> {
    use sha2::Digest;

    let mut writer = io::BufWriter::with_capacity(4096, Sha256Writer(sha2::Sha256::new()));
    write(&mut writer).ok()?;
    writer.flush().ok()?;
    let sha = writer.into_inner().ok()?.0;
    let digest = sha.finalize();
    let prefix = u64::from_be_bytes([
        digest[0], digest[1], digest[2], digest[3], digest[4], digest[5], digest[6], digest[7],
    ]);
    Some(format!("mono-{prefix:016x}"))
}

fn write_json_list<W: Write, T>(
    out: &mut W,
    items: impl Iterator<Item = T>,
    mut write_item: impl FnMut(&mut W, T) -> io::Result<()>,
) -> io::Result<()> {
    out.write_all(b"[")?;
    for (index, item) in items.enumerate() {
        if index != 0 {
            out.write_all(b",")?;
        }
        write_item(out, item)?;
    }
    out.write_all(b"]")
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
}

fn borrowed_session_head_node(node: &urp::Node) -> Option<BorrowedSessionHeadNode<'_>> {
    // Fields are declared in sorted key order, so the streamed SHA-256 digest
    // is byte-for-byte identical to `write_json_sorted` over the `Value` form.
    Some(match node {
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
        _ => return None,
    })
}

fn write_session_head_node(out: &mut impl Write, node: &urp::Node) -> io::Result<()> {
    match borrowed_session_head_node(node) {
        Some(borrowed) => serde_json::to_writer(out, &borrowed).map_err(io::Error::from),
        None => crate::payload::write_json_sorted(out, &canonical_session_head_node(node), None),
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
    let instructions = req.input.iter().filter(|node| {
        matches!(
            node,
            urp::Node::Text { extra_body, .. }
                if extra_body
                    .get(urp::RESPONSES_INSTRUCTION_NODE_EXTRA_KEY)
                    .and_then(Value::as_bool)
                    == Some(true)
        )
    });
    session_affinity_digest(|out| {
        out.write_all(br#"{"head":"#)?;
        write_json_list(out, req.input.iter().take(2), write_session_head_node)?;
        out.write_all(br#","instructions":"#)?;
        write_json_list(out, instructions, write_session_head_node)?;
        out.write_all(b"}")
    })
    .expect("session affinity payload is serializable")
}

/// CM-AFF-2 encoded-body fallback: conversation head without `tools`.
pub(in crate::handlers) fn derive_session_affinity(body: &serde_json::Value) -> Option<String> {
    if let Some(key) = encoded_prompt_cache_key(body) {
        return Some(key);
    }

    let head = ["messages", "input"].iter().find_map(|field| {
        body.get(*field)?
            .as_array()
            .filter(|items| !items.is_empty())
    });
    session_affinity_digest(|out| {
        out.write_all(br#"{"head":"#)?;
        match head {
            Some(items) => write_json_list(out, items.iter().take(2), |out, item| {
                crate::payload::write_json_sorted(out, item, None)
            })?,
            None => out.write_all(b"null")?,
        }
        for key in ["instructions", "system"] {
            write!(out, r#","{key}":"#)?;
            let value = body.get(key).unwrap_or(&Value::Null);
            crate::payload::write_json_sorted(out, value, None)?;
        }
        out.write_all(b"}")
    })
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
