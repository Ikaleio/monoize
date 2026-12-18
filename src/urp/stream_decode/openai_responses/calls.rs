//! Function argument and custom input fragments share one incremental lifecycle.

use super::item::CallAccumulator;
use super::merge::fold_snapshot;
use super::nodes::{part_extra, wire_extra};
use super::state::ResponsesStreamDecoder;
use crate::urp::{NodeDelta, NodeHeader, ToolCallType, UrpStreamEvent};
use serde_json::Value;
use std::borrow::Cow;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CallEvent {
    Item,
    Delta,
    Done,
}

impl ResponsesStreamDecoder {
    pub(super) fn call_event(
        &mut self,
        index: u64,
        custom: bool,
        data: &Value,
        event: CallEvent,
    ) -> Vec<UrpStreamEvent> {
        let item_event = event == CallEvent::Item;
        let snapshot = event != CallEvent::Delta;
        let item = self.item(index);
        if item.node_done {
            return Vec::new();
        }
        item.set_id(
            data.get(if item_event { "id" } else { "item_id" })
                .and_then(Value::as_str),
        );
        item.item_type.get_or_insert_with(|| {
            if custom {
                "custom_tool_call"
            } else {
                "function_call"
            }
            .into()
        });
        item.id
            .get_or_insert_with(crate::urp::synthetic_tool_call_id);
        let call_id = data.get("call_id").and_then(Value::as_str);
        let call = item.call.get_or_insert_with(|| CallAccumulator {
            call_id: call_id.unwrap_or_default().to_owned(),
            tool_type: if custom {
                ToolCallType::Custom
            } else {
                ToolCallType::Function
            },
            namespace: None,
            name: String::new(),
            arguments: String::new(),
        });
        if let Some(id) = call_id {
            call.call_id = id.to_owned();
        }
        if let Some(name) = data.get("name").and_then(Value::as_str) {
            call.name = name.to_owned();
        }
        if let Some(namespace) = data.get("namespace").and_then(Value::as_str) {
            call.namespace = Some(namespace.to_owned());
        }
        let header = (!item.started).then(|| NodeHeader::ToolCall {
            id: item.id.clone(),
            namespace: call.namespace.clone(),
            signature: None,
            tool_type: call.tool_type,
            call_id: call.call_id.clone(),
            name: call.name.clone(),
        });
        let field = if !snapshot {
            "delta"
        } else if custom {
            "input"
        } else {
            "arguments"
        };
        let payload = match data.get(field) {
            Some(Value::String(s)) => Cow::Borrowed(s.as_str()),
            Some(value) if !custom => Cow::Owned(value.to_string()),
            _ => Cow::Borrowed(""),
        };
        let fragment = if snapshot {
            fold_snapshot(&mut call.arguments, &payload)
        } else {
            call.arguments.push_str(&payload);
            Some(payload.into_owned())
        };
        let mut events = Vec::new();
        let node_index = match header {
            Some(header) => self.start_item_node(
                index,
                header,
                if item_event {
                    part_extra(data)
                } else {
                    Default::default()
                },
                &mut events,
            ),
            None => self.item_node_index(index),
        };
        if let Some(arguments) = fragment.filter(|s| !s.is_empty()) {
            events.push(UrpStreamEvent::NodeDelta {
                node_index,
                delta: NodeDelta::ToolCallArguments { arguments },
                usage: None,
                extra_body: if item_event {
                    Default::default()
                } else {
                    wire_extra(
                        data,
                        &[
                            "type",
                            "sequence_number",
                            "delta",
                            "arguments",
                            "input",
                            "item_id",
                            "name",
                            "call_id",
                            "namespace",
                            "output_index",
                            "content_index",
                            "part_index",
                        ],
                    )
                },
            });
        }
        events
    }

    pub(super) fn on_arguments(&mut self, event_name: &str, data: &Value) -> Vec<UrpStreamEvent> {
        let index = self.output_index(data);
        let done = event_name.ends_with(".done");
        if done {
            // The item owns the typed call identity. Record only whether the
            // native arguments event also carried those members.
            for key in ["call_id", "name"] {
                if data.get(key).is_some() {
                    self.item(index).done_fields[event_name][key] = Value::Bool(true);
                }
            }
        }
        self.call_event(
            index,
            event_name.starts_with("response.custom_tool_call_input."),
            data,
            if done {
                CallEvent::Done
            } else {
                CallEvent::Delta
            },
        )
    }
}
