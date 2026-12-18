//! Stateless node, delta, and error conversion helpers for Gemini stream decoding.

use crate::error::AppError;
use crate::urp::decode::gemini::node_extra;
use crate::urp::{Node, NodeDelta, NodeHeader, ToolCallType, UrpStreamEvent};
use axum::http::StatusCode;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

pub(super) fn decode_error(message: String) -> AppError {
    AppError::new(
        StatusCode::BAD_GATEWAY,
        "upstream_stream_decode_failed",
        message,
    )
}

pub(super) fn node_delta(
    node_index: usize,
    delta: NodeDelta,
    extra_body: HashMap<String, Value>,
) -> UrpStreamEvent {
    UrpStreamEvent::NodeDelta {
        node_index: node_index as u32,
        delta,
        usage: None,
        extra_body,
    }
}

/// Whether the fragment of a later frame can extend the node (`append_fragment`).
pub(super) fn is_appendable(node: &Node) -> bool {
    node_extra(node).is_empty()
        && matches!(
            node,
            Node::Text { .. }
                | Node::Reasoning {
                    encrypted: None,
                    ..
                }
        )
}

/// TCI7f: restores a custom tool call that was bridged through a Gemini function declaration.
pub(super) fn restore_custom_bridge_call(node: &mut Node, names: &HashSet<String>) {
    let Node::ToolCall {
        tool_type,
        name,
        arguments,
        ..
    } = node
    else {
        return;
    };
    if *tool_type != ToolCallType::Function || !names.contains(name) {
        return;
    }
    let Ok(Value::Object(object)) = crate::urp::tool_call_json::parse_tool_call_json(arguments)
    else {
        return;
    };
    let Some(input) = object.get("input").and_then(Value::as_str) else {
        return;
    };
    *tool_type = ToolCallType::Custom;
    *arguments = input.to_string();
}

/// The `NodeStart` header of a decoded node. A Gemini call signature arrives with its call, so
/// it travels on the header.
pub(super) fn node_header(node: &Node) -> NodeHeader {
    let mut header = NodeHeader::from(node);
    if let (
        NodeHeader::ToolCall { signature, .. },
        Node::ToolCall {
            signature: Some(call_signature),
            ..
        },
    ) = (&mut header, node)
    {
        *signature = Some(call_signature.clone());
    }
    header
}

/// The whole payload of a decoded node as its first delta. Gemini Parts arrive complete, so the
/// first delta of a node carries everything the Part held.
pub(super) fn initial_delta(node: &Node) -> Option<NodeDelta> {
    match node {
        Node::Text {
            logprobs,
            signature,
            citations,
            content,
            ..
        } => (!content.is_empty()
            || signature.is_some()
            || !citations.is_empty()
            || logprobs.is_some())
        .then(|| NodeDelta::Text {
            logprobs: logprobs.clone(),
            signature: signature.clone(),
            citations: citations.clone(),
            content: content.clone(),
        }),
        Node::Reasoning {
            content,
            encrypted,
            summary,
            source,
            metadata,
            ..
        } => Some(NodeDelta::Reasoning {
            metadata: metadata.clone(),
            content: content.clone(),
            encrypted: encrypted.clone(),
            summary: summary.clone(),
            source: source.clone(),
        }),
        Node::ToolCall { arguments, .. } => Some(NodeDelta::ToolCallArguments {
            arguments: arguments.clone(),
        }),
        Node::Image { source, .. } => Some(NodeDelta::Image {
            source: source.clone(),
        }),
        Node::Audio {
            source, metadata, ..
        } => Some(NodeDelta::Audio {
            source: source.clone(),
            metadata: Box::new(metadata.clone()),
        }),
        Node::File { source, .. } => Some(NodeDelta::File {
            source: source.clone(),
        }),
        Node::Refusal { content, .. } => Some(NodeDelta::Refusal {
            logprobs: None,
            content: content.clone(),
        }),
        _ => None,
    }
}
