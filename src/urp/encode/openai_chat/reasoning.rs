use super::ChatDialect;
use crate::urp::capabilities::{ChatWirePaths, is_chat_opaque};
use crate::urp::wire_options::DownstreamChatReasoningWire;
use crate::urp::{
    CHAT_REASONING_DETAIL_EXTRA_KEY, CHAT_REASONING_SURFACE_EXTRA_KEY,
    CHAT_REASONING_SURFACE_REASONING, CHAT_REASONING_SURFACE_REASONING_CONTENT,
    CHAT_REASONING_SURFACE_REASONING_OPAQUE, Node,
};
use serde_json::{Map, Value, json};

#[derive(Clone, Copy)]
pub(super) enum ReasoningTarget<'a> {
    /// A downstream Chat response message (DC5).
    Response(DownstreamChatReasoningWire),
    /// An assistant-history message of an upstream Chat request (PC8a).
    Request {
        dialect: ChatDialect,
        reasoning_details: bool,
        wire_paths: Option<&'a ChatWirePaths>,
    },
}

impl<'a> ReasoningTarget<'a> {
    pub(super) fn wire_paths(self) -> Option<&'a ChatWirePaths> {
        match self {
            Self::Request { wire_paths, .. } => wire_paths,
            Self::Response(_) => None,
        }
    }
}

/// Plain text of a reasoning node: non-empty content, otherwise non-empty summary.
fn reasoning_plain_text<'a>(content: Option<&'a str>, summary: Option<&'a str>) -> Option<&'a str> {
    content
        .filter(|content| !content.is_empty())
        .or(summary.filter(|summary| !summary.is_empty()))
}

/// Assigns sequential `index` values to synthesized details that carry none (DC5).
fn index_reasoning_details(details: &mut [Map<String, Value>], first: u64) -> u64 {
    let mut next = first;
    for detail in details {
        if let Some(index) = detail.get("index").and_then(Value::as_u64) {
            next = next.max(index + 1);
        } else {
            detail.insert("index".into(), json!(next));
            next += 1;
        }
    }
    next
}

fn insert_deepseek_reasoning(
    message: &mut Map<String, Value>,
    nodes: &[&Node],
    builtin_content: bool,
    builtin_summary: bool,
) {
    let mut content = String::new();
    for node in nodes {
        if let Node::Reasoning {
            content: text,
            summary,
            ..
        } = node
            && let Some(text) = reasoning_plain_text(
                text.as_deref().filter(|_| builtin_content),
                summary.as_deref().filter(|_| builtin_summary),
            )
        {
            content.push_str(text);
        }
    }
    if !content.is_empty() {
        message.insert("reasoning_content".to_string(), Value::String(content));
    }
}

// Synthesized details take indexes above every native one (DC5).
fn first_synthesized_index(nodes: &[&Node], emit_details: bool) -> u64 {
    nodes
        .iter()
        .filter(|_| emit_details)
        .filter_map(|node| match node {
            Node::Reasoning { extra_body, .. } => extra_body
                .get(CHAT_REASONING_DETAIL_EXTRA_KEY)?
                .get("index")?
                .as_u64(),
            _ => None,
        })
        .max()
        .map_or(0, |index| index + 1)
}

/// Writes the Chat reasoning members of one message from its `Reasoning` nodes, in order.
/// Nodes of other kinds are ignored.
pub(super) fn insert_reasoning_fields(
    message: &mut Map<String, Value>,
    nodes: &[&Node],
    target: ReasoningTarget<'_>,
) {
    let paths = target.wire_paths();
    let allows = |key| paths.is_none_or(|paths| !paths.claims(key));
    let builtin_content = paths.is_none_or(|paths| paths.content.is_none());
    let builtin_summary = paths.is_none_or(|paths| paths.summary.is_none());
    let builtin_encrypted = paths.is_none_or(|paths| paths.encrypted.is_none());
    if let ReasoningTarget::Request {
        dialect,
        reasoning_details: false,
        ..
    } = target
    {
        if dialect == ChatDialect::DeepSeek && allows("reasoning_content") {
            insert_deepseek_reasoning(message, nodes, builtin_content, builtin_summary);
        }
        return;
    }
    let mut details = Vec::new();
    let mut reasoning_text = String::new();
    let mut reasoning_content = String::new();
    let mut opaque: Option<Value> = None;
    let emit_details = allows("reasoning_details");
    let emit_reasoning = allows("reasoning");
    let emit_content = allows("reasoning_content");
    let emit_opaque = allows("reasoning_opaque");
    let mut next_index = first_synthesized_index(nodes, emit_details);

    for node in nodes {
        let Node::Reasoning {
            metadata,
            id,
            content,
            encrypted,
            summary,
            source,
            extra_body,
        } = node
        else {
            continue;
        };
        // A scalar surface owns only the typed field it carried; other typed fields that a
        // transform set still render as details.
        let mut content = content.as_deref().filter(|_| builtin_content);
        let summary = summary.as_deref().filter(|_| builtin_summary);
        let mut encrypted = encrypted.as_ref().filter(|_| builtin_encrypted);
        let surface = extra_body
            .get(CHAT_REASONING_SURFACE_EXTRA_KEY)
            .and_then(Value::as_str);
        if let ReasoningTarget::Response(wire) = target
            && let Some(alias) = wire.reasoning_content(content, summary, surface)
        {
            reasoning_content.push_str(alias);
        }
        match surface {
            Some(CHAT_REASONING_SURFACE_REASONING) => {
                let text = content.take();
                if emit_reasoning {
                    reasoning_text.push_str(text.unwrap_or_default());
                }
            }
            Some(CHAT_REASONING_SURFACE_REASONING_CONTENT) => {
                let text = content.take();
                if emit_content {
                    reasoning_content.push_str(text.unwrap_or_default());
                }
            }
            Some(CHAT_REASONING_SURFACE_REASONING_OPAQUE) => {
                if let Some(value) = encrypted
                    .take()
                    .filter(|value| emit_opaque && !value.is_null())
                {
                    opaque = Some(value.clone());
                }
            }
            _ => {}
        }
        let plain = reasoning_plain_text(content, summary);
        let native = extra_body.contains_key(CHAT_REASONING_DETAIL_EXTRA_KEY);
        if emit_details {
            let mut node_details = crate::urp::reasoning::chat_node_details(
                metadata,
                id.as_deref(),
                content,
                summary,
                encrypted,
                source.as_deref(),
                extra_body,
            );
            if !native {
                next_index = index_reasoning_details(&mut node_details, next_index);
            }
            details.extend(node_details.into_iter().map(Value::Object));
        }
        // RC4e: same-Chat details are authoritative in requests; no alias is synthesized.
        if emit_reasoning && (matches!(target, ReasoningTarget::Response(_)) || !native) {
            reasoning_text.push_str(plain.unwrap_or_default());
        }
    }

    write_reasoning_fields(message, reasoning_text, reasoning_content, opaque, details);
}

fn write_reasoning_fields(
    message: &mut Map<String, Value>,
    reasoning_text: String,
    reasoning_content: String,
    opaque: Option<Value>,
    details: Vec<Value>,
) {
    if !reasoning_text.is_empty() {
        message.insert("reasoning".to_string(), Value::String(reasoning_text));
    }
    if !reasoning_content.is_empty() {
        message.insert(
            "reasoning_content".to_string(),
            Value::String(reasoning_content),
        );
    }
    if let Some(opaque) = opaque {
        message.insert("reasoning_opaque".to_string(), opaque);
    }
    if !details.is_empty() {
        message.insert("reasoning_details".to_string(), Value::Array(details));
    }
}

pub(super) fn insert_mapped_reasoning(
    message: &mut Map<String, Value>,
    nodes: &[&Node],
    paths: &ChatWirePaths,
) -> bool {
    let mut content = String::new();
    let mut summary = String::new();
    let mut encrypted = None;
    for node in nodes {
        let Node::Reasoning {
            content: text,
            summary: synopsis,
            encrypted: opaque,
            ..
        } = node
        else {
            continue;
        };
        if paths.content.is_some()
            && let Some(text) = text
        {
            content.push_str(text);
        }
        if paths.summary.is_some()
            && let Some(text) = synopsis
        {
            summary.push_str(text);
        }
        if paths.encrypted.is_some() && encrypted.is_none() {
            encrypted = opaque.as_ref().filter(|value| is_chat_opaque(value));
        }
    }
    let mut wrote = false;
    if let Some(path) = paths.content.as_ref().filter(|_| !content.is_empty()) {
        path.write(message, Value::String(content));
        wrote = true;
    }
    if let Some(path) = paths.summary.as_ref().filter(|_| !summary.is_empty()) {
        path.write(message, Value::String(summary));
        wrote = true;
    }
    if let Some((path, encrypted)) = paths.encrypted.as_ref().zip(encrypted) {
        path.write(message, encrypted.clone());
        wrote = true;
    }
    wrote
}
