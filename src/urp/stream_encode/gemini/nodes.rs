//! Canonical node lifecycle of a live stream: partial text and reasoning, completions, and the
//! queue that decides when a node's Parts reach the wire (GEM-9).

use super::GeminiStreamEncoder;
use super::wire::WireState;
use crate::urp::{GEMINI_FRAME_KEY, Node, NodeDelta, NodeHeader, ProviderProtocol};
use serde_json::Value;
use std::collections::HashMap;

/// Canonical state of one announced node.
#[derive(Default)]
pub(super) struct NodeSlot {
    /// Text, refusal, or reasoning accumulated from deltas; other kinds wait for `NodeDone`.
    pub(super) partial: Option<Node>,
    /// The `NodeDone` node while it waits in the queue.
    complete: Option<Node>,
    pub(super) done: bool,
    thought: Option<ThoughtText>,
    /// A signature arrived. `NodeDone` attaches it, so no later Part may precede that.
    signed: bool,
    /// The very next node carries the signature of this same native Part.
    bound: bool,
    /// The node's place on the wire, set by its first Part.
    pub(super) position: Option<usize>,
}

/// The reasoning text that a live thought shows.
#[derive(Clone, Copy)]
enum ThoughtText {
    Content,
    Summary,
}

impl NodeSlot {
    /// Reduces a complete thought to the text that already streamed. Some providers stream a
    /// summary and complete with raw reasoning, but Gemini cannot retract the emitted thought.
    pub(super) fn project(&self, node: &mut Node, wire: &WireState) {
        if let Some(thought) = self.thought {
            let emitted = self.position.and_then(|position| wire.text(position));
            thought.project(node, emitted);
        }
    }

    fn emit_live(
        &mut self,
        wire: &mut WireState,
        candidates: &mut Vec<Value>,
    ) -> Result<(), String> {
        let Some(node) = self.partial.as_mut().filter(|node| has_live_text(node)) else {
            return Ok(());
        };
        if let Node::Reasoning { content, .. } = &*node {
            let shows_content = content.as_deref().is_some_and(|text| !text.is_empty());
            let thought = *self.thought.get_or_insert(if shows_content {
                ThoughtText::Content
            } else {
                ThoughtText::Summary
            });
            thought.project(node, None);
        }
        wire.emit_live(&mut self.position, node, candidates)
    }
}

impl ThoughtText {
    /// Removes the other reasoning text. A node that holds only the other one shows `emitted`.
    fn project(self, node: &mut Node, emitted: Option<&str>) {
        let Node::Reasoning {
            content, summary, ..
        } = node
        else {
            return;
        };
        let (shown, hidden) = match self {
            Self::Content => (content, summary),
            Self::Summary => (summary, content),
        };
        if hidden.take().is_some() && shown.is_none() {
            *shown = emitted.map(str::to_owned);
        }
    }
}

impl GeminiStreamEncoder {
    pub(super) fn on_node_start(
        &mut self,
        node_index: u32,
        header: NodeHeader,
        extra_body: HashMap<String, Value>,
    ) -> Result<(), String> {
        if self.nodes.contains_key(&node_index) {
            return Err("Gemini stream received a duplicate node start".into());
        }
        self.prompt_blocked |= reports_prompt_block(&extra_body);
        // Controls and foreign provider items have no Part, so no other node waits for them.
        let has_parts = match &header {
            NodeHeader::NextDownstreamEnvelopeExtra => false,
            NodeHeader::ProviderItem {
                origin_protocol, ..
            } => *origin_protocol == ProviderProtocol::Gemini,
            _ => true,
        };
        if has_parts {
            self.queue.push_back(node_index);
        }
        let slot = NodeSlot {
            bound: extra_body.get(GEMINI_FRAME_KEY).and_then(Value::as_str) == Some("bound"),
            signed: matches!(
                header,
                NodeHeader::Text {
                    signature: Some(_),
                    ..
                }
            ),
            partial: partial_node(header, extra_body),
            ..Default::default()
        };
        self.nodes.insert(node_index, slot);
        Ok(())
    }

    pub(super) fn on_node_delta(
        &mut self,
        node_index: u32,
        delta: NodeDelta,
        extra_body: HashMap<String, Value>,
    ) -> Result<Vec<Value>, String> {
        let slot = self
            .nodes
            .get_mut(&node_index)
            .filter(|slot| !slot.done)
            .ok_or("Gemini stream delta requires an open canonical node")?;
        let mut candidates = Vec::new();
        let Some(node) = &mut slot.partial else {
            return Ok(candidates);
        };
        slot.signed |= matches!(
            delta,
            NodeDelta::Reasoning {
                encrypted: Some(_),
                ..
            } | NodeDelta::Text {
                signature: Some(_),
                ..
            }
        );
        apply_delta(node, delta);
        node.extra_body_mut().extend(extra_body);
        if self.queue.contains(&node_index) {
            self.flush_queue(&mut candidates)?;
        } else {
            slot.emit_live(&mut self.wire, &mut candidates)?;
        }
        Ok(self.candidate_frames(candidates))
    }

    pub(super) fn on_node_done(
        &mut self,
        node_index: u32,
        mut node: Node,
    ) -> Result<Vec<Value>, String> {
        let slot = self.nodes.entry(node_index).or_insert_with(|| {
            self.queue.push_back(node_index);
            NodeSlot::default()
        });
        if slot.done {
            return Err("Gemini stream received a duplicate node completion".into());
        }
        slot.done = true;
        slot.partial = None;
        slot.project(&mut node, &self.wire);
        let mut candidates = Vec::new();
        if self.queue.contains(&node_index) {
            slot.complete = Some(node);
            self.flush_queue(&mut candidates)?;
        } else {
            self.wire
                .emit_complete(&mut slot.position, &node, &mut candidates)?;
        }
        Ok(self.candidate_frames(candidates))
    }

    /// Emits Parts in the order in which their nodes started, which tolerates index gaps and the
    /// synthetic indices of transforms. A node leaves the queue once it completed. Its text also
    /// leaves when the next node already streams text. It does not yield to an atomic Part,
    /// because text that continues after that Part could no longer reach its own Part.
    fn flush_queue(&mut self, candidates: &mut Vec<Value>) -> Result<(), String> {
        while let Some(index) = self.queue.front() {
            let next = self.queue.get(1).map(|next| &self.nodes[next]);
            let next_streams = next
                .and_then(|slot| slot.partial.as_ref())
                .is_some_and(has_live_text);
            let bound = self.nodes[index].bound;
            if bound && next.is_none_or(|slot| !slot.done && !next_streams) {
                break;
            }
            let slot = self.nodes.get_mut(index).expect("queued node");
            // Gemini reports a blocked prompt without candidates, so the terminal snapshot
            // decides whether the refusal becomes a Part.
            if self.prompt_blocked
                && self.wire.is_empty()
                && matches!(
                    slot.complete.as_ref().or(slot.partial.as_ref()),
                    Some(Node::Refusal { .. })
                )
            {
                break;
            }
            if let Some(node) = slot.complete.take() {
                self.wire
                    .emit_complete(&mut slot.position, &node, candidates)?;
            } else {
                slot.emit_live(&mut self.wire, candidates)?;
                if slot.signed || slot.position.is_none() || !(next_streams || bound) {
                    break;
                }
            }
            self.queue.pop_front();
        }
        Ok(())
    }
}

pub(super) fn reports_prompt_block(extra_body: &HashMap<String, Value>) -> bool {
    extra_body
        .get("promptFeedback")
        .is_some_and(|feedback| feedback.get("blockReason").is_some())
}

/// The accumulator of a node whose text may stream before the node completes. A signature joins
/// only the complete node.
fn partial_node(header: NodeHeader, extra_body: HashMap<String, Value>) -> Option<Node> {
    match header {
        NodeHeader::Text {
            id,
            role,
            phase,
            citations,
            ..
        } => Some(Node::Text {
            id,
            role,
            phase,
            signature: None,
            citations,
            content: String::new(),
            logprobs: None,
            extra_body,
            cache_breakpoint: None,
        }),
        NodeHeader::Reasoning { id, metadata, .. } => Some(Node::Reasoning {
            id,
            metadata,
            content: None,
            encrypted: None,
            summary: None,
            source: None,
            extra_body,
        }),
        NodeHeader::Refusal { id } => Some(Node::Refusal {
            id,
            content: String::new(),
            logprobs: None,
            extra_body,
        }),
        _ => None,
    }
}

/// The text that a partial node shows on the wire.
pub(super) fn live_text(node: &Node) -> Option<&str> {
    match node {
        Node::Text { content, .. } | Node::Refusal { content, .. } => Some(content),
        Node::Reasoning {
            content, summary, ..
        } => content
            .as_deref()
            .filter(|text| !text.is_empty())
            .or(summary.as_deref()),
        _ => None,
    }
}

fn has_live_text(node: &Node) -> bool {
    live_text(node).is_some_and(|text| !text.is_empty())
}

fn apply_delta(node: &mut Node, delta: NodeDelta) {
    match (node, delta) {
        (
            Node::Text {
                content, citations, ..
            },
            NodeDelta::Text {
                content: fragment,
                citations: next_citations,
                ..
            },
        ) => {
            content.push_str(&fragment);
            for citation in next_citations {
                if !citations.contains(&citation) {
                    citations.push(citation);
                }
            }
        }
        (
            Node::Refusal { content, .. },
            NodeDelta::Refusal {
                content: fragment, ..
            },
        ) => content.push_str(&fragment),
        (
            Node::Reasoning {
                content, summary, ..
            },
            NodeDelta::Reasoning {
                content: fragment,
                summary: next_summary,
                ..
            },
        ) => {
            if let Some(fragment) = fragment {
                content.get_or_insert_default().push_str(&fragment);
            }
            if let Some(fragment) = next_summary {
                summary.get_or_insert_default().push_str(&fragment);
            }
        }
        _ => {}
    }
}
