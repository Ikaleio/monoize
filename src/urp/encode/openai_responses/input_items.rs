//! Request `input[]` items and the request `instructions` carried by input nodes.

use super::items::{ItemTarget, encode_envelope};
use super::reasoning::sanitize_reasoning_request_item;
use crate::urp::Node;
use crate::urp::grouping::{continues_responses_input, envelopes_mut};
use serde_json::Value;

/// Encodes the retained instruction nodes of `input` as structured `instructions` items.
pub(super) fn encode_instruction_items(input: &mut [Node]) -> Vec<Value> {
    let mut items = Vec::new();
    for run in input.split_mut(|node| !node.is_responses_instruction()) {
        for envelope in envelopes_mut(run) {
            encode_envelope(envelope, ItemTarget::Input, false, &mut items);
        }
    }
    items
}

/// System and developer messages are ordered history, not per-turn `instructions`.
pub(super) fn encode_input_items(input: &mut [Node], same_family: bool) -> Vec<Value> {
    let mut items = Vec::new();
    for run in input
        .split_mut(Node::is_responses_instruction)
        .flat_map(|run| {
            run.chunk_by_mut(|prev, next| continues_responses_input(prev, next, same_family))
        })
    {
        for envelope in envelopes_mut(run) {
            encode_envelope(envelope, ItemTarget::Input, true, &mut items);
        }
    }
    for item in &mut items {
        sanitize_request_input_item(item);
    }
    items
}

/// The `input[]` items a later request encodes for these response output
/// nodes when it replays them as history.
pub(crate) fn encode_history_items(output: &[Node], same_family: bool) -> Vec<Value> {
    encode_input_items(&mut output.to_vec(), same_family)
}

/// Removes output-only members that a Responses request rejects on replayed items.
pub(crate) fn sanitize_request_input_item(item: &mut Value) {
    let Some(obj) = item.as_object_mut() else {
        return;
    };
    match obj.get("type").and_then(Value::as_str) {
        Some("reasoning") => sanitize_reasoning_request_item(obj),
        Some("message") => {
            obj.remove("annotations");
            obj.remove("logprobs");
            if obj.get("phase").and_then(Value::as_str) == Some("analysis") {
                obj.remove("phase");
            }
            if let Some(Value::Array(content)) = obj.get_mut("content") {
                for part in content {
                    let Some(part_obj) = part.as_object_mut() else {
                        continue;
                    };
                    let part_type = part_obj.get("type").and_then(Value::as_str);
                    if matches!(part_type, Some("input_text" | "text")) {
                        part_obj.remove("annotations");
                        part_obj.remove("logprobs");
                    }
                    if part_obj.get("phase").and_then(Value::as_str) == Some("analysis") {
                        part_obj.remove("phase");
                    }
                }
            }
        }
        _ => {}
    }
}
