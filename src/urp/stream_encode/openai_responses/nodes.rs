//! Node lifecycles: output-item and content-part allocation (RECON-6, RESP-7) and the
//! fragments each `NodeDone` still owes the wire (STR-15).

use super::deltas::{
    Coordinates, TextDone, emit_delta, finish_arguments, finish_audio, finish_refusal, finish_text,
};
use super::items::{self, done_content_part, start_content_part};
use super::media::{
    image_generation_call_downstream_event, image_generation_call_event_payload,
    image_generation_call_image_event_payload,
};
use super::reasoning::{self, ReasoningSummaryLifecycle};
use super::{ResponsesStreamEncoder, item_id};
use crate::error::AppResult;
use crate::urp::grouping::{GroupKey, Zone};
use crate::urp::stream_helpers::sanitize_responses_output_item_for_frame_limit;
use crate::urp::{
    AudioSource, Node, NodeDelta, NodeHeader, OrdinaryRole, ProviderProtocol,
    RESPONSES_CONTENT_PART_SHAPE_KEY, RESPONSES_IMAGE_GENERATION_CALL_EXTRA_KEY,
    RESPONSES_TEXT_DONE_PHASE_EXTRA_KEY,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NodeKind {
    /// A content part of a `message` item.
    Part,
    Reasoning,
    ToolCall,
    ToolResult,
    /// A native `image_generation_call` item.
    Image,
    /// A Responses-origin opaque output item.
    Provider,
    /// A control node or a foreign provider item: no wire lifecycle (CTL-5, SACC-9).
    Silent,
}

impl NodeKind {
    fn of(header: &NodeHeader, extra_body: &HashMap<String, Value>) -> Self {
        match header {
            NodeHeader::NextDownstreamEnvelopeExtra => Self::Silent,
            NodeHeader::ProviderItem {
                origin_protocol, ..
            } if *origin_protocol != ProviderProtocol::Responses => Self::Silent,
            NodeHeader::ProviderItem { .. }
                if extra_body.contains_key(RESPONSES_CONTENT_PART_SHAPE_KEY) =>
            {
                Self::Part
            }
            NodeHeader::ProviderItem { .. } => Self::Provider,
            NodeHeader::Image { metadata, .. }
                if metadata.generated_image
                    || extra_body.contains_key(RESPONSES_IMAGE_GENERATION_CALL_EXTRA_KEY) =>
            {
                Self::Image
            }
            NodeHeader::Reasoning { .. } => Self::Reasoning,
            NodeHeader::ToolCall { .. } => Self::ToolCall,
            NodeHeader::ToolResult { .. } => Self::ToolResult,
            NodeHeader::Text { .. }
            | NodeHeader::Refusal { .. }
            | NodeHeader::Image { .. }
            | NodeHeader::Audio { .. }
            | NodeHeader::File { .. } => Self::Part,
        }
    }
}

/// The owned `GroupKey` of the last part of the open message.
struct PartKey {
    role: OrdinaryRole,
    phase: Option<String>,
}

impl PartKey {
    fn key(&self) -> GroupKey<'_> {
        GroupKey {
            role: self.role,
            zone: Zone::Content,
            phase: self.phase.as_deref(),
        }
    }
}

pub(super) struct OpenMessage {
    pub(super) output_index: usize,
    last: PartKey,
}

impl OpenMessage {
    /// RECON-6 continuity plus the phase rule that splits `message` items inside one envelope,
    /// as in the non-stream encoder (RECON-7).
    fn accepts(&self, next: GroupKey<'_>) -> bool {
        let last = self.last.key();
        last.continues_with(next) && last.phase == next.phase
    }
}

/// What earlier deltas of one node carried to the wire (STR-15).
#[derive(Default)]
pub(super) struct Streamed {
    /// Text, refusal, audio data, or wire arguments.
    pub(super) text: String,
    pub(super) annotations: usize,
    pub(super) audio_transcript: Option<String>,
    pub(super) raw_reasoning: BTreeMap<u32, String>,
    pub(super) summary: ReasoningSummaryLifecycle,
    pub(super) encrypted: Option<Value>,
    pub(super) source: Option<String>,
}

pub(super) struct NodeState {
    pub(super) kind: NodeKind,
    pub(super) header: NodeHeader,
    pub(super) start_extra: HashMap<String, Value>,
    /// `None` until the node owns an output item: a reasoning item without payload (PR2g)
    /// or a silent node.
    pub(super) output_index: Option<usize>,
    pub(super) content_index: u32,
    pub(super) closed: bool,
    deferred_stub: Option<(Value, Value)>,
    pub(super) streamed: Streamed,
}

/// One downstream output item, addressed by its `output_index`.
pub(super) struct OutputItem {
    /// The item stub, then the accumulated message, then the emitted done item.
    pub(super) item: Value,
    pub(super) added: bool,
    pub(super) done: bool,
    /// Interleaving may end a part before the attributed item-done frame arrives.
    pub(super) awaiting_message_done: bool,
    /// Message parts allocated and not yet done.
    open_parts: u32,
    next_content_index: u32,
}

fn push_item(items: &mut Vec<OutputItem>, item: Value) -> usize {
    items.push(OutputItem {
        item,
        added: false,
        done: false,
        awaiting_message_done: false,
        open_parts: 0,
        next_content_index: 0,
    });
    items.len() - 1
}

impl ResponsesStreamEncoder {
    pub(super) async fn on_node_start(
        &mut self,
        node_index: u32,
        header: NodeHeader,
        extra_body: HashMap<String, Value>,
    ) -> AppResult<()> {
        let kind = NodeKind::of(&header, &extra_body);
        let part_key = GroupKey::of_header(&header, kind == NodeKind::Image)
            .filter(|_| kind == NodeKind::Part)
            .map(|key| PartKey {
                role: key.role,
                phase: key.phase.map(str::to_string),
            });
        let joins = self.wire.agent("response.output_item.added").is_none()
            && matches!(
                (&self.open_message, &part_key),
                (Some(open), Some(key)) if open.accepts(key.key())
            );
        if !joins {
            // Every other node, control nodes included, ends the open message (RECON-6).
            self.close_open_message().await?;
        }
        if matches!(header, NodeHeader::NextDownstreamEnvelopeExtra) {
            items::merge_extra_preserving(&mut self.pending_envelope_extra, &extra_body);
        }
        let mut state = NodeState {
            kind,
            header,
            start_extra: extra_body,
            output_index: None,
            content_index: 0,
            closed: false,
            deferred_stub: None,
            streamed: Streamed::default(),
        };
        match (kind, part_key) {
            (NodeKind::Silent, _) => {}
            (NodeKind::Part, Some(last)) => self.start_part(&mut state, joins, last).await?,
            _ => self.start_item(&mut state).await?,
        }
        self.nodes.insert(node_index, state);
        Ok(())
    }

    /// Opens the content part of `state`, and its message item on the first part.
    async fn start_part(
        &mut self,
        state: &mut NodeState,
        joins: bool,
        last: PartKey,
    ) -> AppResult<()> {
        let output_index = match &self.open_message {
            Some(open) if joins => open.output_index,
            _ => push_item(
                &mut self.items,
                items::item_stub(
                    NodeKind::Part,
                    &state.header,
                    &state.start_extra,
                    &HashMap::new(),
                ),
            ),
        };
        self.open_message = Some(OpenMessage { output_index, last });
        state.output_index = Some(output_index);
        let item = &mut self.items[output_index];
        state.content_index = item.next_content_index;
        item.next_content_index += 1;
        item.open_parts += 1;
        if let Some(obj) = item.item.as_object_mut() {
            items::merge_json_extra_preserving(obj, &self.pending_envelope_extra);
            items::merge_json_extra(obj, &state.start_extra);
            obj.insert("status".to_string(), json!("in_progress"));
        }
        self.pending_envelope_extra.clear();
        if !item.added {
            item.added = true;
            item.awaiting_message_done = self.wire.agent("response.output_item.added").is_some();
            let payload = json!({ "output_index": output_index, "item": item.item.clone() });
            self.wire
                .event("response.output_item.added", payload)
                .await?;
        }
        let payload = json!({
            "output_index": output_index,
            "content_index": state.content_index,
            "item_id": item_id(&item.item),
            "part": start_content_part(&state.header),
        });
        self.wire
            .event("response.content_part.added", payload)
            .await
    }

    async fn start_item(&mut self, state: &mut NodeState) -> AppResult<()> {
        let envelope_extra = std::mem::take(&mut self.pending_envelope_extra);
        let mut stub = items::item_stub(
            state.kind,
            &state.header,
            &state.start_extra,
            &envelope_extra,
        );
        // Some upstream protocols use the call ID as the node ID. Allocate
        // the Responses item identity once, before any event references it.
        if !self.native_response
            && state.kind == NodeKind::ToolCall
            && stub["id"] == stub["call_id"]
        {
            stub["id"] = Value::String(crate::urp::synthetic_tool_call_id());
        }
        let stub = reasoning::added_item_with_duration(stub, self.reasoning_duration_secs());
        let native_empty = matches!(
            &state.header,
            NodeHeader::Reasoning { metadata, .. } if metadata.native_empty
        );
        if state.kind == NodeKind::Reasoning && !native_empty && !reasoning::item_has_payload(&stub)
        {
            state.deferred_stub = Some((stub, self.wire.native_fields.take()));
            return Ok(());
        }
        let output_index = push_item(&mut self.items, stub);
        state.output_index = Some(output_index);
        self.emit_added(output_index).await
    }

    /// PR2g: a reasoning item becomes visible with its first payload.
    async fn ensure_started(&mut self, node_index: u32) -> AppResult<()> {
        let duration = self.reasoning_duration_secs();
        let Some(state) = self.nodes.get_mut(&node_index) else {
            return Ok(());
        };
        let Some((stub, fields)) = state.deferred_stub.take() else {
            return Ok(());
        };
        let stub = reasoning::added_item_with_duration(stub, duration);
        let output_index = push_item(&mut self.items, stub);
        state.output_index = Some(output_index);
        let current = std::mem::replace(&mut self.wire.native_fields, fields);
        let result = self.emit_added(output_index).await;
        self.wire.native_fields = current;
        result
    }

    async fn emit_added(&mut self, output_index: usize) -> AppResult<()> {
        let item = &mut self.items[output_index];
        item.added = true;
        let payload = json!({ "output_index": output_index, "item": item.item.clone() });
        self.wire.event("response.output_item.added", payload).await
    }

    pub(super) async fn on_node_delta(
        &mut self,
        node_index: u32,
        delta: NodeDelta,
        extra_body: HashMap<String, Value>,
    ) -> AppResult<()> {
        if let Some(name) = image_generation_call_downstream_event(&extra_body) {
            let payload = match &delta {
                NodeDelta::Image { source } => Some(image_generation_call_image_event_payload(
                    source,
                    &extra_body,
                )),
                NodeDelta::ProviderItem { data } => {
                    Some(image_generation_call_event_payload(data, &extra_body))
                }
                _ => None,
            };
            if let Some(payload) = payload {
                return self.wire.event(&name, payload).await;
            }
        }
        let Some(kind) = self
            .nodes
            .get(&node_index)
            .filter(|state| !state.closed)
            .map(|state| state.kind)
        else {
            return Ok(());
        };
        if reasoning::delta_has_payload(&delta) {
            self.ensure_started(node_index).await?;
        }
        let Some(state) = self.nodes.get_mut(&node_index) else {
            return Ok(());
        };
        let Some(output_index) = state.output_index else {
            // A reasoning item without payload stays invisible (PR2g) but keeps its source.
            if let NodeDelta::Reasoning {
                source: Some(source),
                ..
            } = &delta
                && !source.is_empty()
            {
                state.streamed.source = Some(source.clone());
            }
            return Ok(());
        };
        let item = &mut self.items[output_index];
        let at = Coordinates {
            item_id: item_id(&item.item),
            output_index,
            content_index: state.content_index,
        };
        match delta {
            NodeDelta::ProviderItem { data } => {
                if kind == NodeKind::Provider {
                    items::merge_provider_delta(&mut item.item, &data);
                }
                Ok(())
            }
            delta => emit_delta(&mut self.wire, &at, state, delta, &extra_body).await,
        }
    }

    pub(super) async fn on_node_done(
        &mut self,
        node_index: u32,
        node: &Node,
        done_extra: &HashMap<String, Value>,
    ) -> AppResult<()> {
        if self
            .nodes
            .get(&node_index)
            .is_some_and(|state| !state.closed)
        {
            self.close_node(node_index, node, done_extra, false).await?;
        }
        Ok(())
    }

    /// Completes the lifecycle of `node_index` with its final `node`. `incomplete` marks a node
    /// the terminal snapshot of a non-completed response discarded (STR3p).
    pub(super) async fn close_node(
        &mut self,
        node_index: u32,
        node: &Node,
        done_extra: &HashMap<String, Value>,
        incomplete: bool,
    ) -> AppResult<()> {
        let Some(kind) = self.nodes.get(&node_index).map(|state| state.kind) else {
            return Ok(());
        };
        // A replayed control node carries its wire members only on the complete node.
        if let Node::NextDownstreamEnvelopeExtra { extra_body } = node {
            items::merge_extra_preserving(&mut self.pending_envelope_extra, extra_body);
        }
        if kind == NodeKind::Reasoning && reasoning::node_has_payload(node) {
            self.ensure_started(node_index).await?;
        }
        let Some(state) = self.nodes.get_mut(&node_index) else {
            return Ok(());
        };
        state.closed = true;
        let Some(output_index) = state.output_index else {
            return Ok(());
        };
        match kind {
            NodeKind::Silent => Ok(()),
            NodeKind::Part => {
                self.finish_part(node_index, output_index, node, done_extra, incomplete)
                    .await
            }
            _ => {
                self.finish_item(node_index, output_index, node, incomplete)
                    .await
            }
        }
    }

    async fn finish_part(
        &mut self,
        node_index: u32,
        output_index: usize,
        node: &Node,
        done_extra: &HashMap<String, Value>,
        incomplete: bool,
    ) -> AppResult<()> {
        let Some(state) = self.nodes.get(&node_index) else {
            return Ok(());
        };
        let at = Coordinates {
            item_id: item_id(&self.items[output_index].item),
            output_index,
            content_index: state.content_index,
        };
        match node {
            Node::Text {
                logprobs,
                citations,
                content,
                ..
            } => {
                let text = TextDone {
                    logprobs,
                    citations,
                    content,
                    phase: done_extra
                        .get(RESPONSES_TEXT_DONE_PHASE_EXTRA_KEY)
                        .and_then(Value::as_str),
                };
                finish_text(&mut self.wire, &at, &state.streamed, text).await?;
            }
            Node::Audio {
                metadata,
                source: AudioSource::Base64 { data, .. },
                ..
            } => {
                let transcript = metadata.transcript.as_deref();
                finish_audio(&mut self.wire, &at, &state.streamed, data, transcript).await?;
            }
            Node::Refusal { content, .. } => {
                finish_refusal(&mut self.wire, &at, &state.streamed.text, content).await?;
            }
            _ => {}
        }
        if let Some(part) = done_content_part(node) {
            let payload = json!({
                "output_index": output_index,
                "content_index": at.content_index,
                "item_id": at.item_id,
                "part": part.clone(),
            });
            self.wire
                .event("response.content_part.done", payload)
                .await?;
            items::set_content_part(
                &mut self.items[output_index].item,
                at.content_index as usize,
                part,
            );
        }
        let item = &mut self.items[output_index];
        item.open_parts = item.open_parts.saturating_sub(1);
        let open = self
            .open_message
            .as_ref()
            .is_some_and(|open| open.output_index == output_index);
        // STR3r: an open message stays open for later parts until its item-done signal.
        if item.open_parts == 0 && !open && !item.awaiting_message_done {
            self.emit_message_done(output_index, incomplete).await?;
        }
        Ok(())
    }

    async fn finish_item(
        &mut self,
        node_index: u32,
        output_index: usize,
        node: &Node,
        incomplete: bool,
    ) -> AppResult<()> {
        let duration = self.reasoning_duration_secs();
        let Some(state) = self.nodes.get_mut(&node_index) else {
            return Ok(());
        };
        let item_id = item_id(&self.items[output_index].item);
        match node {
            Node::Reasoning { .. } => {
                reasoning::finish(
                    &mut self.wire,
                    &item_id,
                    output_index,
                    &mut state.streamed,
                    node,
                )
                .await?;
            }
            Node::ToolCall { .. } => {
                finish_arguments(&mut self.wire, &item_id, output_index, state, node).await?;
            }
            _ => {}
        }
        let item = &mut self.items[output_index];
        let mut done = items::done_item(state.kind, &item.item, node, &state.streamed.text);
        if incomplete && matches!(state.kind, NodeKind::ToolCall | NodeKind::ToolResult) {
            done["status"] = json!("incomplete");
        }
        let done = sanitize_responses_output_item_for_frame_limit(
            &reasoning::item_with_duration(done, Some(duration)),
            self.wire.max_frame_length(),
        );
        item.item = done.clone();
        item.done = true;
        let payload = json!({ "output_index": output_index, "item": done });
        self.wire.event("response.output_item.done", payload).await
    }

    /// Closes the open message. A message with an open part completes with that part.
    async fn close_open_message(&mut self) -> AppResult<()> {
        let Some(output_index) = self.open_message.as_ref().map(|open| open.output_index) else {
            return Ok(());
        };
        if self.items[output_index].awaiting_message_done {
            self.open_message = None;
            return Ok(());
        }
        self.close_message(output_index).await
    }

    /// Ends the message at `output_index` for later parts. A message with an open part
    /// completes with that part.
    pub(super) async fn close_message(&mut self, output_index: usize) -> AppResult<()> {
        self.items[output_index].awaiting_message_done = false;
        if self
            .open_message
            .as_ref()
            .is_some_and(|open| open.output_index == output_index)
        {
            self.open_message = None;
        }
        if self.items[output_index].open_parts == 0 {
            self.emit_message_done(output_index, false).await?;
        }
        Ok(())
    }

    /// `incomplete`: the response ended without completing (STR3p).
    pub(super) async fn emit_message_done(
        &mut self,
        output_index: usize,
        incomplete: bool,
    ) -> AppResult<()> {
        let max_frame_length = self.wire.max_frame_length();
        let item = &mut self.items[output_index];
        if !item.added || item.done {
            return Ok(());
        }
        if incomplete && item.item.get("status").and_then(Value::as_str) == Some("in_progress") {
            item.item["status"] = json!("incomplete");
        }
        let done = sanitize_responses_output_item_for_frame_limit(
            &items::complete_item(item.item.clone()),
            max_frame_length,
        );
        item.item = done.clone();
        item.done = true;
        let payload = json!({ "output_index": output_index, "item": done });
        self.wire.event("response.output_item.done", payload).await
    }
}
