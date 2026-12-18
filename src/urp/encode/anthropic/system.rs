use super::blocks::encode_provider_block;
use crate::urp::encode::merge_extra;
use crate::urp::{Node, OrdinaryRole};
use serde_json::{Map, Value, json};

/// A cross-protocol mid-conversation system or developer block waiting for the next message.
pub(super) struct DeferredSystemBlock {
    pub(super) block: Value,
    /// Instruction text, present only for text blocks; only text can become a reminder.
    pub(super) text: Option<String>,
}

impl DeferredSystemBlock {
    /// Renders the block as reminder text inside a user message (MSG-1a).
    pub(super) fn into_reminder(self) -> Value {
        let mut block = self.block;
        block["text"] = json!(format!(
            "<system-reminder>\n{}\n</system-reminder>",
            self.text.unwrap_or_default()
        ));
        block
    }
}

pub(super) fn encode_system_block(node: &Node) -> Option<Value> {
    match node {
        Node::Text {
            content,
            extra_body,
            ..
        } if !content.is_empty() => {
            let mut block = Map::new();
            block.insert("type".to_string(), json!("text"));
            block.insert("text".to_string(), Value::String(content.clone()));
            merge_extra(&mut block, extra_body);
            Some(Value::Object(block))
        }
        Node::ProviderItem {
            id,
            role: OrdinaryRole::System | OrdinaryRole::Developer,
            origin_protocol,
            item_type,
            body,
            extra_body,
        } => encode_provider_block(*origin_protocol, Some(id), item_type, body, extra_body),
        _ => None,
    }
}
