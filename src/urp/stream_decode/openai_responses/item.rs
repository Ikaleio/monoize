//! Stream state of one upstream Responses output item, keyed by its `output_index`.

use crate::urp::{
    Citation, Node, OrdinaryRole, ProviderProtocol, ReasoningMetadata, ReasoningTextPart,
    ToolCallType,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The output item classes that terminal reconciliation pairs (PR6c).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ItemClass {
    Reasoning,
    Message,
    ToolCall,
    ToolResult,
    ProviderItem,
}

impl ItemClass {
    /// The class of a native item `type`. Generated images live in assistant messages.
    pub(super) fn of_type(item_type: &str) -> Option<Self> {
        match item_type {
            "" => None,
            "reasoning" => Some(Self::Reasoning),
            "message" | "image_generation_call" => Some(Self::Message),
            "function_call" | "custom_tool_call" => Some(Self::ToolCall),
            "function_call_output" | "custom_tool_call_output" => Some(Self::ToolResult),
            _ => Some(Self::ProviderItem),
        }
    }
}

/// One message content part. `node_index` is set when its `NodeStart` went out.
#[derive(Debug, Default)]
pub(super) struct ContentSlot {
    pub(super) node_index: Option<u32>,
    pub(super) node: Option<Node>,
    pub(super) done: bool,
    pub(super) added_agent: Option<Value>,
    /// A text/refusal/audio done frame precedes the part's single NodeDone.
    pub(super) done_fields: Value,
    /// `phase` of the part's `response.output_text.done` event.
    pub(super) done_phase: Option<String>,
}

/// Reasoning payload accumulated for the terminal comparison (PR6c).
#[derive(Debug, Default)]
pub(super) struct ReasoningAccumulator {
    pub(super) content: BTreeMap<u32, String>,
    pub(super) part_agents: BTreeMap<u64, Value>,
    /// Raw reasoning parts whose native `response.content_part.added` arrived.
    pub(super) framed_parts: BTreeSet<u32>,
    pub(super) summary: BTreeMap<u64, String>,
    pub(super) encrypted: Option<Value>,
    pub(super) source: Option<String>,
    pub(super) extra_body: HashMap<String, Value>,
}

impl ReasoningAccumulator {
    pub(super) fn merge_source(&mut self, value: &Value) {
        if let Some(source) = value
            .get("source")
            .and_then(Value::as_str)
            .filter(|source| !source.is_empty())
        {
            self.source = Some(source.to_string());
        }
    }

    pub(super) fn has_typed_output(&self) -> bool {
        !self.content.is_empty() || !self.summary.is_empty() || self.encrypted.is_some()
    }

    fn node(&self, id: Option<String>) -> Node {
        Node::Reasoning {
            metadata: ReasoningMetadata {
                content_parts: part_shapes(self.content.values(), "reasoning_text"),
                summary_parts: part_shapes(self.summary.values(), "summary_text"),
                ..Default::default()
            },
            id,
            content: (!self.content.is_empty())
                .then(|| self.content.values().map(String::as_str).collect()),
            encrypted: self.encrypted.clone(),
            summary: (!self.summary.is_empty())
                .then(|| self.summary.values().map(String::as_str).collect()),
            source: self.source.clone(),
            extra_body: self.extra_body.clone(),
        }
    }
}

fn part_shapes<'a>(
    parts: impl ExactSizeIterator<Item = &'a String>,
    kind: &str,
) -> Option<Vec<ReasoningTextPart>> {
    (parts.len() > 1).then(|| {
        parts
            .map(|text| ReasoningTextPart {
                byte_length: text.len(),
                extra_body: HashMap::from([("type".to_owned(), json!(kind))]),
            })
            .collect()
    })
}

/// Tool-call slot accumulated from item snapshots and argument deltas (PR6c).
#[derive(Debug)]
pub(super) struct CallAccumulator {
    pub(super) call_id: String,
    pub(super) tool_type: ToolCallType,
    pub(super) namespace: Option<String>,
    pub(super) name: String,
    pub(super) arguments: String,
}

impl CallAccumulator {
    fn node(&self, id: Option<String>) -> Node {
        Node::ToolCall {
            namespace: self.namespace.clone(),
            signature: None,
            id,
            tool_type: self.tool_type,
            call_id: self.call_id.clone(),
            name: self.name.clone(),
            arguments: self.arguments.clone(),
            extra_body: HashMap::new(),
            cache_breakpoint: None,
        }
    }
}

/// Everything the decoder tracks for one upstream output item.
#[derive(Debug, Default)]
pub(super) struct OutputItem {
    /// Native `type` from `response.output_item.added` or `.done`.
    pub(super) item_type: Option<String>,
    /// Upstream item id. A message without one gets a synthetic id that its nodes share.
    pub(super) id: Option<String>,
    pub(super) role: Option<OrdinaryRole>,
    /// Message `phase` from `response.output_item.added`.
    pub(super) phase: Option<String>,
    /// Item-level wire members, carried by the item's envelope control node.
    pub(super) extra: HashMap<String, Value>,
    /// The message stub can arrive well before its first content node.
    pub(super) added_agent: Option<Value>,
    /// Arguments and raw reasoning finish before the item's NodeDone.
    pub(super) done_fields: Value,
    /// Node index of the emitted envelope control node.
    pub(super) control: Option<u32>,
    /// Node index of the item's own node (every item kind except messages), allocated by the
    /// first event that needs it. `started` records that its `NodeStart` went out.
    pub(super) node_index: Option<u32>,
    pub(super) started: bool,
    pub(super) node_done: bool,
    /// Annotations keyed by (content index, annotation index).
    pub(super) citations: BTreeMap<(u64, u64), Citation>,
    pub(super) content: BTreeMap<u64, ContentSlot>,
    pub(super) reasoning: ReasoningAccumulator,
    pub(super) call: Option<CallAccumulator>,
}

impl OutputItem {
    pub(super) fn role(&self) -> OrdinaryRole {
        self.role.unwrap_or(OrdinaryRole::Assistant)
    }

    pub(super) fn is_reasoning(&self) -> bool {
        self.item_type.as_deref() == Some("reasoning")
    }

    /// Records a non-empty upstream item id.
    pub(super) fn set_id(&mut self, id: Option<&str>) {
        if let Some(id) = id.filter(|id| !id.is_empty())
            && self.id.as_deref() != Some(id)
        {
            self.id = Some(id.to_string());
        }
    }

    /// The id shared by the item's message nodes.
    pub(super) fn message_id(&mut self) -> String {
        self.id
            .get_or_insert_with(crate::urp::synthetic_message_id)
            .clone()
    }

    pub(super) fn citations_for(&self, content_index: u64) -> Vec<Citation> {
        self.citations
            .iter()
            .filter(|((part, _), _)| *part == content_index)
            .map(|(_, citation)| citation.clone())
            .collect()
    }

    pub(super) fn record_part_citations(&mut self, part: &Value, content_index: u64) {
        let Some(annotations) = part.get("annotations").and_then(Value::as_array) else {
            return;
        };
        for (annotation_index, annotation) in (0u64..).zip(annotations) {
            self.citations.insert(
                (content_index, annotation_index),
                Citation::decode(annotation.clone(), ProviderProtocol::Responses),
            );
        }
    }

    /// Whether the item's nodes are message content parts rather than one item node.
    pub(super) fn is_message(&self) -> bool {
        match self.item_type.as_deref() {
            Some(item_type) => item_type == "message",
            None => !self.content.is_empty(),
        }
    }

    /// The class from the native type, else from what the stream accumulated.
    pub(super) fn class(&self) -> Option<ItemClass> {
        if let Some(item_type) = &self.item_type {
            return ItemClass::of_type(item_type);
        }
        if !self.content.is_empty() {
            Some(ItemClass::Message)
        } else if self.call.is_some() {
            Some(ItemClass::ToolCall)
        } else {
            self.reasoning
                .has_typed_output()
                .then_some(ItemClass::Reasoning)
        }
    }

    /// The node of a tool-call item, or of a reasoning item with payload, as the stream
    /// accumulated it. Other items keep no accumulated node: their terminal snapshot is their
    /// final state.
    pub(super) fn accumulated_node(&self) -> Option<Node> {
        if let Some(call) = &self.call {
            return Some(call.node(self.id.clone()));
        }
        self.reasoning
            .has_typed_output()
            .then(|| self.reasoning.node(self.id.clone()))
    }

    /// The reconstruction slot for the terminal merge (PR6c): a message's envelope control and
    /// content in content-index order, or the item's accumulated node.
    pub(super) fn accumulated_nodes(&self) -> Vec<Node> {
        if !self.is_message() {
            return self.accumulated_node().into_iter().collect();
        }
        let mut nodes: Vec<Node> = self
            .content
            .values()
            .filter_map(|slot| slot.node.clone())
            .collect();
        if !nodes.is_empty() && !self.extra.is_empty() {
            let control = Node::NextDownstreamEnvelopeExtra {
                extra_body: self.extra.clone(),
            };
            nodes.insert(0, control);
        }
        nodes
    }
}
