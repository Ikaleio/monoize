//! Incremental raw reasoning, summary parts, and atomic encrypted snapshots.

use super::merge::fold_snapshot;
use super::nodes::wire_extra;
use super::state::ResponsesStreamDecoder;
use crate::urp::{
    Node, NodeDelta, NodeHeader, ReasoningMetadata, ReasoningSummaryEvent, UrpStreamEvent,
};
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Clone, Copy)]
enum Part {
    Raw(Option<u32>),
    Summary(Option<u64>),
}

impl ResponsesStreamDecoder {
    fn reasoning_start(&mut self, index: u64, events: &mut Vec<UrpStreamEvent>) -> u32 {
        let item = self.item(index);
        if item.started {
            return self.item_node_index(index);
        }
        item.item_type.get_or_insert_with(|| "reasoning".into());
        let header = NodeHeader::reasoning(item.id.clone());
        self.start_item_node(index, header, HashMap::new(), events)
    }

    fn reasoning_text(
        &mut self,
        index: u64,
        part: Part,
        text: &str,
        snapshot: bool,
        mut extra_body: HashMap<String, Value>,
        events: &mut Vec<UrpStreamEvent>,
    ) {
        if text.is_empty() {
            return;
        }
        let node_index = self.reasoning_start(index, events);
        let item = self.item(index);
        let stored = match part {
            Part::Raw(i) => item.reasoning.content.entry(i.unwrap_or(0)).or_default(),
            Part::Summary(i) => item.reasoning.summary.entry(i.unwrap_or(0)).or_default(),
        };
        let suffix = if snapshot {
            fold_snapshot(stored, text)
        } else {
            stored.push_str(text);
            Some(text.to_owned())
        };
        let Some(suffix) = suffix else {
            return;
        };
        let mut metadata = ReasoningMetadata {
            item_id: item.id.clone(),
            ..Default::default()
        };
        let (content, summary) = match part {
            Part::Raw(i) => {
                metadata.content_index = i;
                metadata.unframed_content_part =
                    !item.reasoning.framed_parts.contains(&i.unwrap_or(0));
                if let Some(agent) = item
                    .reasoning
                    .part_agents
                    .remove(&u64::from(i.unwrap_or(0)))
                {
                    super::frame::put_agent(&mut extra_body, "response.content_part.added", agent);
                }
                (Some(suffix), None)
            }
            Part::Summary(i) => {
                metadata.summary_index = i;
                (None, Some(suffix))
            }
        };
        events.push(UrpStreamEvent::NodeDelta {
            node_index,
            delta: NodeDelta::Reasoning {
                metadata,
                content,
                encrypted: None,
                summary,
                source: item.reasoning.source.clone(),
            },
            usage: None,
            extra_body,
        });
    }

    pub(super) fn reasoning_part_snapshot(
        &mut self,
        data: &Value,
        part: &Value,
    ) -> Vec<UrpStreamEvent> {
        let index = self.reasoning_identity(data);
        let mut events = Vec::new();
        self.reasoning_start(index, &mut events);
        self.item(index)
            .reasoning
            .framed_parts
            .insert(raw_index(data).unwrap_or(0));
        self.reasoning_text(
            index,
            Part::Raw(raw_index(data)),
            part.get("text").and_then(Value::as_str).unwrap_or_default(),
            true,
            HashMap::new(),
            &mut events,
        );
        events
    }

    fn reasoning_identity(&mut self, data: &Value) -> u64 {
        let index = self.output_index(data);
        let item = self.item(index);
        item.set_id(data.get("item_id").and_then(Value::as_str));
        item.reasoning.merge_source(data);
        index
    }

    pub(super) fn on_reasoning_delta(
        &mut self,
        event_name: &str,
        data: &Value,
    ) -> Vec<UrpStreamEvent> {
        let index = self.reasoning_identity(data);
        let raw = event_name.starts_with("response.reasoning_text.");
        let part = if raw {
            Part::Raw(raw_index(data))
        } else {
            Part::Summary(data.get("summary_index").and_then(Value::as_u64))
        };
        let text = data
            .get("delta")
            .or_else(|| data.get("text"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let mut events = Vec::new();
        self.reasoning_text(
            index,
            part,
            text,
            event_name.ends_with(".done"),
            wire_extra(
                data,
                &[
                    "type",
                    "sequence_number",
                    "item_id",
                    "delta",
                    "text",
                    "output_index",
                    "content_index",
                    "part_index",
                    "summary_index",
                    "source",
                ],
            ),
            &mut events,
        );
        events
    }

    pub(super) fn on_summary_event(
        &mut self,
        event_name: &str,
        data: &Value,
    ) -> Vec<UrpStreamEvent> {
        let index = self.reasoning_identity(data);
        let summary_index = data.get("summary_index").and_then(Value::as_u64);
        let mut events = Vec::new();
        let node_index = self.reasoning_start(index, &mut events);
        let text = data
            .get("text")
            .or_else(|| data.pointer("/part/text"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let part = || {
            data.get("part")
                .cloned()
                .unwrap_or_else(|| json!({"type":"summary_text"}))
        };
        let summary_event = match event_name {
            "response.reasoning_summary_part.added" => {
                // The part text follows the added event as a delta.
                let mut stub = part();
                if let Some(Value::String(stub_text)) = stub.get_mut("text") {
                    stub_text.clear();
                }
                ReasoningSummaryEvent::PartAdded { part: stub }
            }
            "response.reasoning_summary_text.done" => ReasoningSummaryEvent::TextDone {
                text: text.to_owned(),
            },
            _ => ReasoningSummaryEvent::PartDone {
                part: part(),
                status: data
                    .get("status")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            },
        };
        let added = matches!(summary_event, ReasoningSummaryEvent::PartAdded { .. });
        if !added {
            self.reasoning_text(
                index,
                Part::Summary(summary_index),
                text,
                true,
                HashMap::new(),
                &mut events,
            );
        }
        let item = self.item(index);
        events.push(UrpStreamEvent::NodeDelta {
            node_index,
            delta: NodeDelta::Reasoning {
                metadata: ReasoningMetadata {
                    item_id: item.id.clone(),
                    summary_index,
                    summary_event: Some(Box::new(summary_event)),
                    ..Default::default()
                },
                content: None,
                encrypted: None,
                summary: None,
                source: item.reasoning.source.clone(),
            },
            usage: None,
            extra_body: HashMap::new(),
        });
        if added {
            self.reasoning_text(
                index,
                Part::Summary(summary_index),
                text,
                true,
                HashMap::new(),
                &mut events,
            );
        }
        events
    }

    pub(super) fn reasoning_snapshot(
        &mut self,
        index: u64,
        item: &Value,
        done_node: Option<&Node>,
        events: &mut Vec<UrpStreamEvent>,
    ) {
        if let Some(content) = item
            .get("content")
            .and_then(Value::as_array)
            .filter(|parts| !parts.is_empty())
        {
            for (i, part) in (0u32..).zip(content) {
                if part["type"] == "reasoning_text"
                    && let Some(text) = part["text"].as_str()
                {
                    self.reasoning_text(
                        index,
                        Part::Raw(Some(i)),
                        text,
                        true,
                        HashMap::new(),
                        events,
                    );
                }
            }
        } else if let Some(text) = item.get("text").and_then(Value::as_str) {
            self.reasoning_text(index, Part::Raw(None), text, true, HashMap::new(), events);
        }
        if let Some(summary) = item.get("summary").and_then(Value::as_array) {
            for (i, part) in (0u64..).zip(summary) {
                if part["type"] == "summary_text"
                    && let Some(text) = part["text"].as_str()
                {
                    self.reasoning_text(
                        index,
                        Part::Summary(Some(i)),
                        text,
                        true,
                        HashMap::new(),
                        events,
                    );
                }
            }
        }
        if let Some(Node::Reasoning {
            encrypted: Some(encrypted),
            ..
        }) = done_node
        {
            let node_index = self.item_node_index(index);
            let item = self.item(index);
            item.reasoning.encrypted = Some(encrypted.clone());
            events.push(UrpStreamEvent::NodeDelta {
                node_index,
                delta: NodeDelta::Reasoning {
                    metadata: ReasoningMetadata {
                        item_id: item.id.clone(),
                        atomic_encrypted: true,
                        ..Default::default()
                    },
                    content: None,
                    summary: None,
                    encrypted: Some(encrypted.clone()),
                    source: item.reasoning.source.clone(),
                },
                usage: None,
                extra_body: HashMap::new(),
            });
        }
    }
}

fn raw_index(data: &Value) -> Option<u32> {
    data.get("content_index")
        .or_else(|| data.get("part_index"))
        .and_then(Value::as_u64)
        .and_then(|index| u32::try_from(index).ok())
}
