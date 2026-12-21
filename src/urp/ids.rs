use super::{Node, ProviderProtocol, ToolCallType};
use xxhash_rust::xxh3::{xxh3_64, xxh3_128};

pub fn synthetic_message_id() -> String {
    format!("msg_urp_{}", uuid::Uuid::new_v4().simple())
}

pub fn synthetic_reasoning_id() -> String {
    format!("rs_urp_{}", uuid::Uuid::new_v4().simple())
}

pub fn synthetic_tool_call_id() -> String {
    format!("fc_urp_{}", uuid::Uuid::new_v4().simple())
}

pub fn synthetic_provider_item_id() -> String {
    format!("pi_urp_{}", uuid::Uuid::new_v4().simple())
}

fn identifier_chars(id: &str) -> bool {
    id.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

pub(crate) fn is_responses_item_id(id: &str, prefix: &str) -> bool {
    id.strip_prefix(prefix)
        .is_some_and(|tail| !tail.is_empty() && identifier_chars(tail))
}

fn history_kind(node: &Node) -> Option<&str> {
    use ToolCallType::{Custom, Function};
    Some(match node {
        Node::Image { metadata, .. } if metadata.generated_image => "image_generation_call",
        Node::Text { .. }
        | Node::Image { .. }
        | Node::File { .. }
        | Node::Audio { .. }
        | Node::Refusal { .. } => "message",
        Node::ToolCall {
            tool_type: Function,
            ..
        } => "function_call",
        Node::ToolCall {
            tool_type: Custom, ..
        } => "custom_tool_call",
        Node::ToolResult {
            tool_type: Function,
            ..
        } => "function_call_output",
        Node::ToolResult {
            tool_type: Custom, ..
        } => "custom_tool_call_output",
        Node::ProviderItem {
            item_type, body, ..
        } if body.get("id").is_some() && body.get("encrypted_content").is_none() => item_type,
        _ => return None,
    })
}

// Only rewrite replayable item IDs. Encrypted reasoning, compaction and
// remote references cannot acquire a new identity.
fn responses_item_alias(kind: &str, id: &str) -> Option<String> {
    let prefix = match kind {
        "message" => "msg_",
        "function_call" => "fc_",
        "function_call_output" => "fco_",
        "custom_tool_call" => "ctc_",
        "custom_tool_call_output" => "ctco_",
        "agent_message" => "amsg_",
        "additional_tools" => "at_",
        "local_shell_call" => "lsh_",
        "tool_search_call" => "tsc_",
        "tool_search_output" => "tso_",
        "web_search_call" => "ws_",
        "image_generation_call" => "ig_",
        _ => return None,
    };
    if id.is_empty() || is_responses_item_id(id, prefix) {
        return None;
    }
    // Two fixed-width XXH3 outputs give the 48 hex digits after "mz".
    // Hash only the original ID, without the process-specific cache key.
    let bytes = id.as_bytes();
    Some(format!(
        "{prefix}mz{:032x}{:016x}",
        xxh3_128(bytes),
        xxh3_64(bytes)
    ))
}

// Both ends of a tool exchange use the same alias, independent of item type.
fn tool_call_alias(id: &str, protocol: ProviderProtocol) -> Option<String> {
    if identifier_chars(id) {
        return None;
    }
    let hash = xxh3_128(id.as_bytes());
    match protocol {
        ProviderProtocol::Messages => Some(format!("toolu_mz{:022x}", hash & (u128::MAX >> 40))),
        ProviderProtocol::ChatCompletion | ProviderProtocol::Responses => {
            Some(format!("call_mz{:030x}", hash & (u128::MAX >> 8)))
        }
        _ => None,
    }
}

/// Adapt only the current attempt, before measuring its reusable prefix.
pub(crate) fn normalize_history_ids(nodes: &mut [Node], protocol: ProviderProtocol) {
    for node in nodes {
        if protocol == ProviderProtocol::Responses
            && let Some(id) = node.id()
            && let Some(kind) = history_kind(node)
            && let Some(alias) = responses_item_alias(kind, id)
        {
            node.set_id(Some(alias));
        }
        if let Node::ToolCall { call_id, .. } | Node::ToolResult { call_id, .. } = node
            && let Some(alias) = tool_call_alias(call_id, protocol)
        {
            *call_id = alias;
        }
    }
}
