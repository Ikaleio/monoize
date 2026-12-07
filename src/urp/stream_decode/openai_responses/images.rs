//! Image generation progress and completion events.

use super::nodes::{image_node, node_extra, start_header, wire_extra};
use super::state::ResponsesStreamDecoder;
use crate::urp::{Node, NodeDelta, RESPONSES_IMAGE_GENERATION_CALL_EXTRA_KEY, UrpStreamEvent};
use serde_json::{Value, json};
use std::collections::HashMap;

fn progress_extra(event_name: &str, payload: &Value) -> HashMap<String, Value> {
    let mut extra = wire_extra(
        payload,
        &[
            "type",
            "sequence_number",
            "partial_image_b64",
            "b64_json",
            "result",
        ],
    );
    extra.insert(
        "provider_event_type".to_string(),
        Value::String(event_name.to_string()),
    );
    extra
}

impl ResponsesStreamDecoder {
    /// An `image_generation.completed` image belongs to no output item and gets its own node.
    pub(super) fn on_image_completed(&mut self, data: &Value) -> Vec<UrpStreamEvent> {
        let Some(mut node) = image_node(data) else {
            return Vec::new();
        };
        // An SSE-named event may omit the `type` member that marks the native image.
        node.extra_body_mut()
            .entry(RESPONSES_IMAGE_GENERATION_CALL_EXTRA_KEY.to_owned())
            .or_insert_with(|| json!({}));
        let node_index = self.allocate();
        self.standalone_images
            .push((node_index, node.id().cloned()));
        let extra_body = node_extra(&node).clone();
        vec![
            UrpStreamEvent::NodeStart {
                node_index,
                header: start_header(&node),
                extra_body: extra_body.clone(),
            },
            UrpStreamEvent::NodeDone {
                node_index,
                node,
                usage: None,
                extra_body,
            },
        ]
    }

    /// A partial image becomes an image delta of the item's node; other progress events carry
    /// only their members.
    pub(super) fn on_image_call_event(
        &mut self,
        event_name: &str,
        data: &Value,
    ) -> Vec<UrpStreamEvent> {
        let node_index = self.item_node_index(self.output_index(data));
        if event_name.ends_with(".partial_image")
            && let Some(Node::Image { source, .. }) = image_node(data)
        {
            let extra_body = progress_extra(event_name, data);
            return vec![UrpStreamEvent::NodeDelta {
                node_index,
                delta: NodeDelta::Image { source },
                usage: None,
                extra_body,
            }];
        }
        vec![UrpStreamEvent::NodeDelta {
            node_index,
            delta: NodeDelta::ProviderItem { data: Value::Null },
            usage: None,
            extra_body: progress_extra(event_name, data),
        }]
    }
}
