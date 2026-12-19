//! The message-compatible envelope boundary of RECON-6, shared by non-stream
//! and stream encoders (RSTRUCT-5).

use super::{
    Node, NodeHeader, OrdinaryRole, RESPONSES_CONTENT_PART_SHAPE_KEY,
    RESPONSES_IMAGE_GENERATION_CALL_EXTRA_KEY, is_internal_key,
};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    Reasoning,
    Content,
    Action,
}

/// The members of an ordinary node that decide its envelope membership.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupKey<'a> {
    pub role: OrdinaryRole,
    pub zone: Zone,
    pub phase: Option<&'a str>,
}

impl<'a> GroupKey<'a> {
    /// `None` for a `ToolResult` and for a control node, which always end the open envelope.
    pub fn of_node(node: &'a Node) -> Option<Self> {
        let (zone, phase) = match node {
            Node::Reasoning { .. } => (Zone::Reasoning, None),
            Node::Image { extra_body, .. }
                if extra_body.contains_key(RESPONSES_IMAGE_GENERATION_CALL_EXTRA_KEY) =>
            {
                (Zone::Action, None)
            }
            Node::Text { phase, .. } => (Zone::Content, phase.as_deref()),
            Node::Image { .. } | Node::Audio { .. } | Node::File { .. } | Node::Refusal { .. } => {
                (Zone::Content, None)
            }
            Node::ProviderItem { extra_body, .. }
                if extra_body.contains_key(RESPONSES_CONTENT_PART_SHAPE_KEY) =>
            {
                (Zone::Content, None)
            }
            Node::ToolCall { .. } | Node::ProviderItem { .. } => (Zone::Action, None),
            Node::ToolResult { .. } | Node::NextDownstreamEnvelopeExtra { .. } => return None,
        };
        Some(Self {
            role: node.role()?,
            zone,
            phase,
        })
    }

    /// The key of a node announced by `header`. `image_generation_call` states whether an
    /// `Image` header belongs to a Responses image-generation item, which the header cannot
    /// express itself.
    pub fn of_header(header: &'a NodeHeader, image_generation_call: bool) -> Option<Self> {
        let assistant = OrdinaryRole::Assistant;
        let (role, zone, phase) = match header {
            NodeHeader::Reasoning { .. } => (assistant, Zone::Reasoning, None),
            NodeHeader::Image { role, .. } if image_generation_call => (*role, Zone::Action, None),
            NodeHeader::Text { role, phase, .. } => (*role, Zone::Content, phase.as_deref()),
            NodeHeader::Image { role, .. }
            | NodeHeader::Audio { role, .. }
            | NodeHeader::File { role, .. } => (*role, Zone::Content, None),
            NodeHeader::Refusal { .. } => (assistant, Zone::Content, None),
            NodeHeader::ToolCall { .. } => (assistant, Zone::Action, None),
            NodeHeader::ProviderItem { role, .. } => (*role, Zone::Action, None),
            NodeHeader::ToolResult { .. } | NodeHeader::NextDownstreamEnvelopeExtra => return None,
        };
        Some(Self { role, zone, phase })
    }

    /// Whether a node with key `next` joins the envelope whose last node has key `self`.
    pub fn continues_with(self, next: GroupKey<'_>) -> bool {
        let phase_boundary =
            self.zone == Zone::Content && next.zone == Zone::Content && self.phase != next.phase;
        let zone_boundary = match next.zone {
            Zone::Reasoning => matches!(self.zone, Zone::Content | Zone::Action),
            Zone::Content => self.zone == Zone::Action,
            Zone::Action => false,
        };
        self.role == next.role && !phase_boundary && !zone_boundary
    }
}

/// Whether `next` shares the envelope of the ordinary node `previous`.
pub fn continues_message(previous: &Node, next: &Node) -> bool {
    match (GroupKey::of_node(previous), GroupKey::of_node(next)) {
        (Some(previous), Some(next)) => previous.continues_with(next),
        _ => false,
    }
}

/// Responses encoding and WebSocket prefix accounting must agree on input item boundaries.
pub(crate) fn continues_responses_input(previous: &Node, next: &Node, same_family: bool) -> bool {
    if matches!(previous, Node::NextDownstreamEnvelopeExtra { .. }) {
        return true;
    }
    if next
        .extra_body()
        .contains_key(super::RESPONSES_INPUT_SHAPE_KEY)
    {
        return false;
    }
    // Imported prompt blocks have no Responses message boundary marker.
    same_family
        || !matches!(
            next.role(),
            Some(OrdinaryRole::System | OrdinaryRole::Developer)
        )
}

/// One consumable envelope over a borrowed node sequence.
#[derive(Debug)]
pub enum Envelope<'a> {
    /// A maximal run of ordinary nodes that share one wire message.
    Message {
        role: OrdinaryRole,
        /// The `id` of the first node when that node is content; the wire message id.
        id: Option<&'a str>,
        nodes: &'a [Node],
        /// Wire members of the control nodes that precede the run (CTL-7, CTL-8).
        extra: HashMap<String, Value>,
    },
    ToolResult {
        node: &'a Node,
        /// Members of the control nodes that precede the result. The node's own extras win.
        extra: HashMap<String, Value>,
    },
}

enum EnvelopeSpan {
    Message {
        start: usize,
        end: usize,
        extra: HashMap<String, Value>,
    },
    ToolResult {
        index: usize,
        extra: HashMap<String, Value>,
    },
}

fn envelope_spans(nodes: &[Node]) -> Vec<EnvelopeSpan> {
    struct OpenRun<'a> {
        start: usize,
        last: GroupKey<'a>,
        extra: HashMap<String, Value>,
    }

    let mut spans = Vec::new();
    let mut pending: HashMap<String, Value> = HashMap::new();
    let mut run: Option<OpenRun<'_>> = None;
    for (index, node) in nodes.iter().enumerate() {
        let key = GroupKey::of_node(node);
        if let Some(open) = run.as_mut()
            && let Some(key) = key
            && open.last.continues_with(key)
        {
            open.last = key;
            continue;
        }
        if let Some(open) = run.take() {
            spans.push(EnvelopeSpan::Message {
                start: open.start,
                end: index,
                extra: open.extra,
            });
        }
        match (key, node) {
            (Some(key), _) => {
                let mut extra = std::mem::take(&mut pending);
                extra.retain(|key, _| !is_internal_key(key));
                run = Some(OpenRun {
                    start: index,
                    last: key,
                    extra,
                });
            }
            (None, Node::NextDownstreamEnvelopeExtra { extra_body }) => {
                pending.extend(extra_body.iter().map(|(k, v)| (k.clone(), v.clone())));
            }
            (None, _) => spans.push(EnvelopeSpan::ToolResult {
                index,
                extra: std::mem::take(&mut pending),
            }),
        }
    }
    if let Some(open) = run {
        spans.push(EnvelopeSpan::Message {
            start: open.start,
            end: nodes.len(),
            extra: open.extra,
        });
    }
    spans
}

/// Splits `nodes` into envelopes under RECON-6. A control node that no envelope follows is
/// discarded (CTL-11).
pub fn envelopes(nodes: &[Node]) -> Vec<Envelope<'_>> {
    envelope_spans(nodes)
        .into_iter()
        .map(|span| match span {
            EnvelopeSpan::Message { start, end, extra } => {
                let slice = &nodes[start..end];
                Envelope::Message {
                    role: slice[0].role().unwrap_or(OrdinaryRole::Assistant),
                    id: message_id(&slice[0]),
                    nodes: slice,
                    extra,
                }
            }
            EnvelopeSpan::ToolResult { index, extra } => Envelope::ToolResult {
                node: &nodes[index],
                extra,
            },
        })
        .collect()
}

/// Mutable counterpart of [`Envelope`] that allows encoders to move large text
/// and media buffers out of consumed request nodes without cloning.
#[derive(Debug)]
pub enum EnvelopeMut<'a> {
    Message {
        role: OrdinaryRole,
        id: Option<String>,
        nodes: &'a mut [Node],
        extra: HashMap<String, Value>,
    },
    ToolResult {
        node: &'a mut Node,
        extra: HashMap<String, Value>,
    },
}

/// Splits `nodes` into mutable envelopes under the same RECON-6 boundaries as [`envelopes`].
pub fn envelopes_mut(nodes: &mut [Node]) -> Vec<EnvelopeMut<'_>> {
    let spans = envelope_spans(nodes);
    let mut out = Vec::with_capacity(spans.len());
    let mut cursor = 0usize;
    let mut rest = nodes;
    for span in spans {
        match span {
            EnvelopeSpan::Message { start, end, extra } => {
                let (_, after_prefix) = rest.split_at_mut(start - cursor);
                let (slice, tail) = after_prefix.split_at_mut(end - start);
                let role = slice[0].role().unwrap_or(OrdinaryRole::Assistant);
                let id = message_id(&slice[0]).map(str::to_owned);
                out.push(EnvelopeMut::Message {
                    role,
                    id,
                    nodes: slice,
                    extra,
                });
                rest = tail;
                cursor = end;
            }
            EnvelopeSpan::ToolResult { index, extra } => {
                let (_, after_prefix) = rest.split_at_mut(index - cursor);
                let (slice, tail) = after_prefix.split_at_mut(1);
                out.push(EnvelopeMut::ToolResult {
                    node: &mut slice[0],
                    extra,
                });
                rest = tail;
                cursor = index + 1;
            }
        }
    }
    out
}

fn message_id(node: &Node) -> Option<&str> {
    match node {
        Node::Text { id, .. }
        | Node::Image { id, .. }
        | Node::Audio { id, .. }
        | Node::File { id, .. }
        | Node::Refusal { id, .. } => id.as_deref(),
        _ => None,
    }
}
