use super::super::{CacheBreakpoint, Citation, TokenLogprob};
use super::lossless::{SafeNodeExtra, restore_shadowed_extra};
use super::{
    AudioSource, FileSource, ImageSource, MediaMetadata, Node, OrdinaryRole, ProviderProtocol,
    ReasoningMetadata, ToolCallType, ToolResultContent,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

const RESERVED_TEXT: &[&str] = &[
    "type",
    "logprobs",
    "citations",
    "signature",
    "id",
    "role",
    "content",
    "phase",
    "cache_breakpoint",
];
const RESERVED_MEDIA: &[&str] = &["type", "metadata", "id", "role", "source"];
const RESERVED_REFUSAL: &[&str] = &["type", "logprobs", "id", "content"];
const RESERVED_REASONING: &[&str] = &[
    "type",
    "metadata",
    "id",
    "content",
    "encrypted",
    "summary",
    "source",
];
const RESERVED_TOOL_CALL: &[&str] = &[
    "type",
    "namespace",
    "signature",
    "id",
    "tool_type",
    "call_id",
    "name",
    "arguments",
    "cache_breakpoint",
];
const RESERVED_PROVIDER_ITEM: &[&str] =
    &["type", "id", "origin_protocol", "role", "item_type", "body"];
const RESERVED_TOOL_RESULT: &[&str] = &[
    "type",
    "signature",
    "namespace",
    "name",
    "id",
    "tool_type",
    "call_id",
    "is_error",
    "content",
    "cache_breakpoint",
];
const RESERVED_ENVELOPE: &[&str] = &["type"];

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum NodeSer<'a> {
    Text {
        #[serde(skip_serializing_if = "Option::is_none")]
        logprobs: &'a Option<Vec<TokenLogprob>>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        citations: &'a Vec<Citation>,
        #[serde(skip_serializing_if = "Option::is_none")]
        signature: &'a Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        id: &'a Option<String>,
        role: OrdinaryRole,
        content: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        phase: &'a Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        cache_breakpoint: &'a Option<CacheBreakpoint>,
        #[serde(flatten)]
        extra_body: SafeNodeExtra<'a>,
    },
    Image {
        metadata: &'a MediaMetadata,
        #[serde(skip_serializing_if = "Option::is_none")]
        id: &'a Option<String>,
        role: OrdinaryRole,
        source: &'a ImageSource,
        #[serde(flatten)]
        extra_body: SafeNodeExtra<'a>,
    },
    Audio {
        metadata: &'a MediaMetadata,
        #[serde(skip_serializing_if = "Option::is_none")]
        id: &'a Option<String>,
        role: OrdinaryRole,
        source: &'a AudioSource,
        #[serde(flatten)]
        extra_body: SafeNodeExtra<'a>,
    },
    File {
        metadata: &'a MediaMetadata,
        #[serde(skip_serializing_if = "Option::is_none")]
        id: &'a Option<String>,
        role: OrdinaryRole,
        source: &'a FileSource,
        #[serde(flatten)]
        extra_body: SafeNodeExtra<'a>,
    },
    Refusal {
        #[serde(skip_serializing_if = "Option::is_none")]
        logprobs: &'a Option<Vec<TokenLogprob>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        id: &'a Option<String>,
        content: &'a str,
        #[serde(flatten)]
        extra_body: SafeNodeExtra<'a>,
    },
    Reasoning {
        metadata: &'a ReasoningMetadata,
        #[serde(skip_serializing_if = "Option::is_none")]
        id: &'a Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        content: &'a Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        encrypted: &'a Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        summary: &'a Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        source: &'a Option<String>,
        #[serde(flatten)]
        extra_body: SafeNodeExtra<'a>,
    },
    ToolCall {
        #[serde(skip_serializing_if = "Option::is_none")]
        namespace: &'a Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        signature: &'a Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        id: &'a Option<String>,
        tool_type: ToolCallType,
        call_id: &'a str,
        name: &'a str,
        arguments: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        cache_breakpoint: &'a Option<CacheBreakpoint>,
        #[serde(flatten)]
        extra_body: SafeNodeExtra<'a>,
    },
    ProviderItem {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: &'a Option<String>,
        origin_protocol: ProviderProtocol,
        role: OrdinaryRole,
        item_type: &'a str,
        body: &'a Value,
        #[serde(flatten)]
        extra_body: SafeNodeExtra<'a>,
    },
    ToolResult {
        #[serde(skip_serializing_if = "Option::is_none")]
        signature: &'a Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        namespace: &'a Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        name: &'a Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        id: &'a Option<String>,
        tool_type: ToolCallType,
        call_id: &'a str,
        is_error: bool,
        content: &'a [ToolResultContent],
        #[serde(skip_serializing_if = "Option::is_none")]
        cache_breakpoint: &'a Option<CacheBreakpoint>,
        #[serde(flatten)]
        extra_body: SafeNodeExtra<'a>,
    },
    NextDownstreamEnvelopeExtra {
        #[serde(flatten)]
        extra_body: SafeNodeExtra<'a>,
    },
}

fn serialize_content_node(node: &Node) -> Option<NodeSer<'_>> {
    Some(match node {
        Node::Text {
            logprobs,
            citations,
            signature,
            id,
            role,
            content,
            phase,
            cache_breakpoint,
            extra_body,
        } => NodeSer::Text {
            logprobs,
            citations,
            signature,
            id,
            role: *role,
            content,
            phase,
            cache_breakpoint,
            extra_body: SafeNodeExtra::new(extra_body, RESERVED_TEXT),
        },
        Node::Image {
            metadata,
            id,
            role,
            source,
            extra_body,
        } => NodeSer::Image {
            metadata,
            id,
            role: *role,
            source,
            extra_body: SafeNodeExtra::new(extra_body, RESERVED_MEDIA),
        },
        Node::Audio {
            metadata,
            id,
            role,
            source,
            extra_body,
        } => NodeSer::Audio {
            metadata,
            id,
            role: *role,
            source,
            extra_body: SafeNodeExtra::new(extra_body, RESERVED_MEDIA),
        },
        Node::File {
            metadata,
            id,
            role,
            source,
            extra_body,
        } => NodeSer::File {
            metadata,
            id,
            role: *role,
            source,
            extra_body: SafeNodeExtra::new(extra_body, RESERVED_MEDIA),
        },
        Node::Refusal {
            logprobs,
            id,
            content,
            extra_body,
        } => NodeSer::Refusal {
            logprobs,
            id,
            content,
            extra_body: SafeNodeExtra::new(extra_body, RESERVED_REFUSAL),
        },
        _ => return None,
    })
}

fn serialize_structured_node(node: &Node) -> NodeSer<'_> {
    match node {
        Node::Reasoning {
            metadata,
            id,
            content,
            encrypted,
            summary,
            source,
            extra_body,
        } => NodeSer::Reasoning {
            metadata,
            id,
            content,
            encrypted,
            summary,
            source,
            extra_body: SafeNodeExtra::new(extra_body, RESERVED_REASONING),
        },
        Node::ToolCall {
            namespace,
            signature,
            id,
            tool_type,
            call_id,
            name,
            arguments,
            cache_breakpoint,
            extra_body,
        } => NodeSer::ToolCall {
            namespace,
            signature,
            id,
            tool_type: *tool_type,
            call_id,
            name,
            arguments,
            cache_breakpoint,
            extra_body: SafeNodeExtra::new(extra_body, RESERVED_TOOL_CALL),
        },
        Node::ProviderItem {
            id,
            origin_protocol,
            role,
            item_type,
            body,
            extra_body,
        } => NodeSer::ProviderItem {
            id,
            origin_protocol: *origin_protocol,
            role: *role,
            item_type,
            body,
            extra_body: SafeNodeExtra::new(extra_body, RESERVED_PROVIDER_ITEM),
        },
        Node::ToolResult {
            signature,
            namespace,
            name,
            id,
            tool_type,
            call_id,
            is_error,
            content,
            cache_breakpoint,
            extra_body,
        } => NodeSer::ToolResult {
            signature,
            namespace,
            name,
            id,
            tool_type: *tool_type,
            call_id,
            is_error: *is_error,
            content,
            cache_breakpoint,
            extra_body: SafeNodeExtra::new(extra_body, RESERVED_TOOL_RESULT),
        },
        Node::NextDownstreamEnvelopeExtra { extra_body } => NodeSer::NextDownstreamEnvelopeExtra {
            extra_body: SafeNodeExtra::new(extra_body, RESERVED_ENVELOPE),
        },
        Node::Text { .. }
        | Node::Image { .. }
        | Node::Audio { .. }
        | Node::File { .. }
        | Node::Refusal { .. } => unreachable!("handled by serialize_content_node"),
    }
}

impl Serialize for Node {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let ser = serialize_content_node(self).unwrap_or_else(|| serialize_structured_node(self));
        ser.serialize(serializer)
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum NodeDe {
    Text {
        #[serde(default)]
        logprobs: Option<Vec<TokenLogprob>>,
        #[serde(default)]
        citations: Vec<Citation>,
        #[serde(default)]
        signature: Option<Value>,
        id: Option<String>,
        role: OrdinaryRole,
        content: String,
        phase: Option<String>,
        #[serde(default)]
        cache_breakpoint: Option<CacheBreakpoint>,
        #[serde(flatten)]
        extra_body: HashMap<String, Value>,
    },
    Image {
        #[serde(default)]
        metadata: MediaMetadata,
        id: Option<String>,
        role: OrdinaryRole,
        source: ImageSource,
        #[serde(flatten)]
        extra_body: HashMap<String, Value>,
    },
    Audio {
        #[serde(default)]
        metadata: MediaMetadata,
        id: Option<String>,
        role: OrdinaryRole,
        source: AudioSource,
        #[serde(flatten)]
        extra_body: HashMap<String, Value>,
    },
    File {
        #[serde(default)]
        metadata: MediaMetadata,
        id: Option<String>,
        role: OrdinaryRole,
        source: FileSource,
        #[serde(flatten)]
        extra_body: HashMap<String, Value>,
    },
    Refusal {
        #[serde(default)]
        logprobs: Option<Vec<TokenLogprob>>,
        id: Option<String>,
        content: String,
        #[serde(flatten)]
        extra_body: HashMap<String, Value>,
    },
    Reasoning {
        #[serde(default)]
        metadata: ReasoningMetadata,
        id: Option<String>,
        content: Option<String>,
        encrypted: Option<Value>,
        summary: Option<String>,
        source: Option<String>,
        #[serde(flatten)]
        extra_body: HashMap<String, Value>,
    },
    ToolCall {
        #[serde(default)]
        namespace: Option<String>,
        #[serde(default)]
        signature: Option<Value>,
        id: Option<String>,
        #[serde(default)]
        tool_type: ToolCallType,
        call_id: String,
        name: String,
        arguments: String,
        #[serde(default)]
        cache_breakpoint: Option<CacheBreakpoint>,
        #[serde(flatten)]
        extra_body: HashMap<String, Value>,
    },
    ProviderItem {
        id: Option<String>,
        origin_protocol: ProviderProtocol,
        role: OrdinaryRole,
        item_type: String,
        body: Value,
        #[serde(flatten)]
        extra_body: HashMap<String, Value>,
    },
    ToolResult {
        #[serde(default)]
        signature: Option<Value>,
        #[serde(default)]
        namespace: Option<String>,
        #[serde(default)]
        name: Option<String>,
        id: Option<String>,
        #[serde(default)]
        tool_type: ToolCallType,
        call_id: String,
        #[serde(default)]
        is_error: bool,
        content: Vec<ToolResultContent>,
        #[serde(default)]
        cache_breakpoint: Option<CacheBreakpoint>,
        #[serde(flatten)]
        extra_body: HashMap<String, Value>,
    },
    NextDownstreamEnvelopeExtra {
        #[serde(flatten)]
        extra_body: HashMap<String, Value>,
    },
}

enum DeserializedNode {
    Done(Node),
    Structured(NodeDe),
}

fn deserialize_content_node(de: NodeDe) -> DeserializedNode {
    DeserializedNode::Done(match de {
        NodeDe::Text {
            logprobs,
            citations,
            signature,
            id,
            role,
            content,
            phase,
            cache_breakpoint,
            extra_body,
        } => Node::Text {
            logprobs,
            citations,
            signature,
            id,
            role,
            content,
            phase,
            cache_breakpoint,
            extra_body,
        },
        NodeDe::Image {
            metadata,
            id,
            role,
            source,
            extra_body,
        } => Node::Image {
            metadata,
            id,
            role,
            source,
            extra_body,
        },
        NodeDe::Audio {
            metadata,
            id,
            role,
            source,
            extra_body,
        } => Node::Audio {
            metadata,
            id,
            role,
            source,
            extra_body,
        },
        NodeDe::File {
            metadata,
            id,
            role,
            source,
            extra_body,
        } => Node::File {
            metadata,
            id,
            role,
            source,
            extra_body,
        },
        NodeDe::Refusal {
            logprobs,
            id,
            content,
            extra_body,
        } => Node::Refusal {
            logprobs,
            id,
            content,
            extra_body,
        },
        other => return DeserializedNode::Structured(other),
    })
}

fn deserialize_structured_node(de: NodeDe) -> Node {
    match de {
        NodeDe::Reasoning {
            metadata,
            id,
            content,
            encrypted,
            summary,
            source,
            extra_body,
        } => Node::Reasoning {
            metadata,
            id,
            content,
            encrypted,
            summary,
            source,
            extra_body,
        },
        NodeDe::ToolCall {
            namespace,
            signature,
            id,
            tool_type,
            call_id,
            name,
            arguments,
            cache_breakpoint,
            extra_body,
        } => Node::ToolCall {
            namespace,
            signature,
            id,
            tool_type,
            call_id,
            name,
            arguments,
            cache_breakpoint,
            extra_body,
        },
        NodeDe::ProviderItem {
            id,
            origin_protocol,
            role,
            item_type,
            body,
            extra_body,
        } => Node::ProviderItem {
            id,
            origin_protocol,
            role,
            item_type,
            body,
            extra_body,
        },
        NodeDe::ToolResult {
            signature,
            namespace,
            name,
            id,
            tool_type,
            call_id,
            is_error,
            content,
            cache_breakpoint,
            extra_body,
        } => Node::ToolResult {
            signature,
            namespace,
            name,
            id,
            tool_type,
            call_id,
            is_error,
            content,
            cache_breakpoint,
            extra_body,
        },
        NodeDe::NextDownstreamEnvelopeExtra { extra_body } => {
            Node::NextDownstreamEnvelopeExtra { extra_body }
        }
        NodeDe::Text { .. }
        | NodeDe::Image { .. }
        | NodeDe::Audio { .. }
        | NodeDe::File { .. }
        | NodeDe::Refusal { .. } => unreachable!("handled by deserialize_content_node"),
    }
}

impl<'de> Deserialize<'de> for Node {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut node = match deserialize_content_node(NodeDe::deserialize(deserializer)?) {
            DeserializedNode::Done(node) => node,
            DeserializedNode::Structured(de) => deserialize_structured_node(de),
        };
        restore_shadowed_extra(node.extra_body_mut());
        Ok(node)
    }
}
