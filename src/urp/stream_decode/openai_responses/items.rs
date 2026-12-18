//! Output item lifecycle: `response.output_item.added` and `response.output_item.done`.

use super::calls::CallEvent;
use super::merge::merge_nodes;
use super::nodes::{
    content_indices, first_item_node, item_extra, item_nodes, node_extra, part_extra, part_node,
    start_header, string_member,
};
use super::state::ResponsesStreamDecoder;
use crate::urp::stream_helpers::extract_responses_message_phase;
use crate::urp::{
    NodeHeader, OrdinaryRole, RESPONSES_EVENT_FIELDS_EXTRA_KEY, RESPONSES_MESSAGE_DONE_CONTROL,
    RESPONSES_TEXT_DONE_PHASE_EXTRA_KEY, UrpStreamEvent, node_is_empty_text,
};
use serde_json::Value;
use std::collections::HashMap;

pub(super) fn item_type(item: &Value) -> &str {
    item.get("type").and_then(Value::as_str).unwrap_or("")
}

/// Role of an output item; a role URP does not model reads as assistant.
fn item_role(item: &Value) -> OrdinaryRole {
    match item.get("role").and_then(Value::as_str) {
        Some("system") => OrdinaryRole::System,
        Some("developer") => OrdinaryRole::Developer,
        Some("user") => OrdinaryRole::User,
        _ => OrdinaryRole::Assistant,
    }
}

fn is_tool_result(kind: &str) -> bool {
    matches!(kind, "function_call_output" | "custom_tool_call_output")
}

/// `NodeDone.extra_body` of a content part, carrying a native done-event `phase`.
pub(super) fn content_done_extra(
    mut extra_body: HashMap<String, Value>,
    done_phase: Option<String>,
) -> HashMap<String, Value> {
    if let Some(phase) = done_phase {
        extra_body.insert(
            RESPONSES_TEXT_DONE_PHASE_EXTRA_KEY.to_string(),
            Value::String(phase),
        );
    }
    extra_body
}

impl ResponsesStreamDecoder {
    pub(super) fn on_item_added(&mut self, data: &Value) -> Vec<UrpStreamEvent> {
        let Some(item) = data.get("item") else {
            return Vec::new();
        };
        let output_index = self.output_index(data);
        let kind = item_type(item);
        self.record_item_snapshot(output_index, item);
        let pending = if kind == "message" {
            self.pending_request_envelope.take()
        } else {
            None
        };
        let slot = self.item(output_index);
        slot.item_type = Some(kind.to_string());
        slot.role = Some(item_role(item));
        slot.phase = extract_responses_message_phase(item);
        if kind == "message" {
            slot.message_id();
            if let Some(extra) = pending {
                slot.extra = extra;
            }
        }
        // Tool items keep their members on the node; an envelope control would shift stream
        // node positions relative to the terminal output.
        if !matches!(kind, "function_call" | "custom_tool_call") && !is_tool_result(kind) {
            for (key, value) in if kind == "reasoning" {
                part_extra(item)
            } else {
                item_extra(item)
            } {
                slot.extra.entry(key).or_insert(value);
            }
        }
        if kind == "message" {
            let mut events = Vec::new();
            for (index, node) in content_indices(item).into_iter().zip(item_nodes(item)) {
                self.record_part_snapshot(output_index, index, node, &mut events);
            }
            return events;
        }
        if matches!(kind, "function_call" | "custom_tool_call") {
            return self.call_event(
                output_index,
                kind == "custom_tool_call",
                item,
                CallEvent::Item,
            );
        }
        if slot.started {
            return Vec::new();
        }
        let header = if kind == "image_generation_call" {
            NodeHeader::Image {
                metadata: Default::default(),
                id: string_member(item, "id"),
                role: OrdinaryRole::Assistant,
            }
        } else if let Some(node) = first_item_node(item) {
            start_header(&node)
        } else if kind == "reasoning" {
            // An id-less reasoning item without payload decodes to no node.
            NodeHeader::Reasoning {
                metadata: Default::default(),
                id: None,
            }
        } else {
            return Vec::new();
        };
        let extra_body = if kind == "reasoning" {
            part_extra(item)
        } else {
            item_extra(item)
        };
        let mut events = Vec::new();
        self.start_item_node(output_index, header, extra_body, &mut events);
        if kind == "reasoning" {
            self.reasoning_snapshot(output_index, item, None, &mut events);
        }
        events
    }

    pub(super) fn on_item_done(&mut self, data: &Value) -> Vec<UrpStreamEvent> {
        let Some(item) = data.get("item") else {
            return Vec::new();
        };
        let output_index = self.output_index(data);
        self.record_item_snapshot(output_index, item);
        self.item(output_index)
            .item_type
            .get_or_insert_with(|| item_type(item).to_string());
        let mut events = self.close_item(output_index, item);
        if let Some(UrpStreamEvent::NodeDone { extra_body, .. }) = events.last_mut() {
            let fields = &mut self.item(output_index).done_fields;
            if !fields.is_null() {
                extra_body.insert(RESPONSES_EVENT_FIELDS_EXTRA_KEY.into(), fields.take());
            }
        }
        events
    }

    /// Records identity and metadata before processing the item payload.
    fn record_item_snapshot(&mut self, output_index: u64, item: &Value) {
        let kind = item_type(item);
        let slot = self.item(output_index);
        if let Some(parts) = item.get("content").and_then(Value::as_array) {
            for (content_index, part) in (0u64..).zip(parts) {
                slot.record_part_citations(part, content_index);
            }
        }
        slot.set_id(item.get("id").and_then(Value::as_str));
        if kind == "reasoning" {
            slot.reasoning.merge_source(item);
            for (key, value) in part_extra(item) {
                slot.reasoning.extra_body.entry(key).or_insert(value);
            }
        }
    }

    /// Completes an item from a done snapshot.
    fn close_item(&mut self, output_index: u64, item: &Value) -> Vec<UrpStreamEvent> {
        match item_type(item) {
            "message" => self.close_message(output_index, item),
            "function_call" | "custom_tool_call" => {
                let mut events = self.call_event(
                    output_index,
                    item_type(item) == "custom_tool_call",
                    item,
                    CallEvent::Item,
                );
                let slot = self.item(output_index);
                if !slot.node_done
                    && let Some(mut node) = slot.accumulated_node()
                {
                    let extra_body = part_extra(item);
                    *node.extra_body_mut() = extra_body.clone();
                    slot.node_done = true;
                    events.push(UrpStreamEvent::NodeDone {
                        node_index: self.item_node_index(output_index),
                        node,
                        usage: None,
                        extra_body,
                    });
                }
                events
            }
            "reasoning" => self.close_reasoning(output_index, item),
            _ => self.close_plain_item(output_index, item),
        }
    }

    /// The done snapshot replaces the accumulated content; an empty snapshot text keeps the
    /// accumulated text. Every part not yet done completes, then the item's own members follow
    /// as a control.
    fn close_message(&mut self, output_index: u64, item: &Value) -> Vec<UrpStreamEvent> {
        let mut events = Vec::new();
        for (index, node) in content_indices(item).into_iter().zip(item_nodes(item)) {
            self.record_part_snapshot(output_index, index, node, &mut events);
        }
        let slot = self.item(output_index);
        let open: Vec<u64> = slot
            .content
            .iter()
            .filter(|(_, content)| !content.done && content.node.is_some())
            .map(|(content_index, _)| *content_index)
            .collect();
        for content_index in open {
            self.complete_content(output_index, content_index, &mut events);
        }
        events.push(UrpStreamEvent::ProviderControl {
            protocol: "responses".to_string(),
            event_name: RESPONSES_MESSAGE_DONE_CONTROL.to_string(),
            data: Value::Object(
                item_extra(item)
                    .into_iter()
                    .chain(
                        self.item(output_index)
                            .id
                            .clone()
                            .map(|id| ("id".into(), Value::String(id))),
                    )
                    .collect(),
            ),
            extra_body: HashMap::new(),
        });
        events
    }

    pub(super) fn complete_content(
        &mut self,
        output_index: u64,
        content_index: u64,
        events: &mut Vec<UrpStreamEvent>,
    ) {
        let Some(node_index) = self.ensure_content_started(output_index, content_index, events)
        else {
            return;
        };
        let slot = self
            .item(output_index)
            .content
            .get_mut(&content_index)
            .unwrap();
        if slot.done {
            return;
        }
        let Some(node) = &slot.node else { return };
        slot.done = true;
        let mut extra_body = content_done_extra(node_extra(node).clone(), slot.done_phase.take());
        if !slot.done_fields.is_null() {
            extra_body.insert(
                RESPONSES_EVENT_FIELDS_EXTRA_KEY.into(),
                slot.done_fields.take(),
            );
        }
        events.push(UrpStreamEvent::NodeDone {
            node_index,
            node: node.clone(),
            usage: None,
            extra_body,
        });
    }

    fn close_reasoning(&mut self, output_index: u64, item: &Value) -> Vec<UrpStreamEvent> {
        let slot = self.item(output_index);
        if slot.node_done {
            return Vec::new();
        }
        let node =
            first_item_node(item).unwrap_or_else(|| part_node(item, slot.role(), slot.id.clone()));
        let started = slot.started;
        let mut events = Vec::new();
        let node_index = if started {
            self.item_node_index(output_index)
        } else {
            self.start_item_node(
                output_index,
                start_header(&node),
                part_extra(item),
                &mut events,
            )
        };
        self.reasoning_snapshot(output_index, item, Some(&node), &mut events);
        let slot = self.item(output_index);
        let node = slot
            .accumulated_node()
            .and_then(|current| merge_nodes(&current, &node).ok())
            .unwrap_or(node);
        slot.node_done = true;
        events.push(UrpStreamEvent::NodeDone {
            node_index,
            node,
            usage: None,
            extra_body: part_extra(item),
        });
        events
    }

    /// Completes an item kind without an accumulator; its done node is the item's state.
    fn close_plain_item(&mut self, output_index: u64, item: &Value) -> Vec<UrpStreamEvent> {
        if self.item(output_index).node_done {
            return Vec::new();
        }
        let Some(node) = first_item_node(item).filter(|node| !node_is_empty_text(node)) else {
            return Vec::new();
        };
        let extra_body = if is_tool_result(item_type(item)) {
            item_extra(item)
        } else {
            part_extra(item)
        };
        let mut events = Vec::new();
        let node_index = if self.item(output_index).started {
            self.item_node_index(output_index)
        } else {
            let header = start_header(&node);
            self.start_item_node(output_index, header, extra_body.clone(), &mut events)
        };
        self.item(output_index).node_done = true;
        events.push(UrpStreamEvent::NodeDone {
            node_index,
            node,
            usage: None,
            extra_body,
        });
        events
    }
}
