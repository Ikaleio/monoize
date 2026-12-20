//! Remove raw or envelope-wrapped opaque payloads before tool signature projection.

use crate::urp::{Node, NodeDelta, NodeHeader, UrpStreamEvent};

pub(super) fn strip_encrypted_in_node(node: &mut Node) {
    match node {
        Node::ToolCall { signature, .. } => *signature = None,
        Node::Reasoning {
            encrypted,
            extra_body,
            ..
        } => {
            *encrypted = None;
            extra_body.remove("encrypted_content");
        }
        Node::NextDownstreamEnvelopeExtra { extra_body } => {
            extra_body.remove("encrypted_content");
        }
        _ => {}
    }
}

pub(super) fn strip_encrypted_in_stream_event(event: &mut UrpStreamEvent) {
    match event {
        UrpStreamEvent::NodeStart {
            header: NodeHeader::ToolCall { signature, .. },
            ..
        } => *signature = None,
        UrpStreamEvent::NodeStart {
            header: NodeHeader::Reasoning { encrypted, .. },
            extra_body,
            ..
        } => {
            *encrypted = None;
            extra_body.remove("encrypted_content");
        }
        UrpStreamEvent::NodeStart {
            header: NodeHeader::NextDownstreamEnvelopeExtra,
            extra_body,
            ..
        } => {
            extra_body.remove("encrypted_content");
        }
        UrpStreamEvent::NodeDelta {
            delta: NodeDelta::Reasoning { encrypted, .. },
            ..
        } => *encrypted = None,
        UrpStreamEvent::NodeDone { node, .. } => strip_encrypted_in_node(node),
        UrpStreamEvent::ResponseDone { output, .. } => {
            for entry in output {
                strip_encrypted_in_node(&mut entry.node);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tool_signature_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn stripping_call_signature_prevents_wire_transport_for_node_and_header() {
        let mut node: Node = serde_json::from_value(json!({
            "type":"tool_call", "call_id":"c", "name":"run", "arguments":"{}", "signature":"secret"
        }))
        .unwrap();
        strip_encrypted_in_node(&mut node);
        assert!(matches!(
            node,
            Node::ToolCall {
                signature: None,
                ..
            }
        ));
        let mut event: UrpStreamEvent = serde_json::from_value(json!({
            "event":"node_start", "node_index":0,
            "header":{"type":"tool_call", "call_id":"c", "name":"run", "signature":"secret"}
        }))
        .unwrap();
        strip_encrypted_in_stream_event(&mut event);
        assert!(matches!(
            event,
            UrpStreamEvent::NodeStart {
                header: NodeHeader::ToolCall {
                    signature: None,
                    ..
                },
                ..
            }
        ));
    }
}
