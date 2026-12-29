//! Only a client history can return an envelope. Consume exactly one layer, even when another
//! copy of the gateway supplied the original state. A broken envelope never becomes vendor data.

use crate::urp::{Kind, Losses, Node, Owner, Protocol, Sealed, Shared};

fn returned(state: &Sealed) -> Option<Option<Sealed>> {
    if state.model.is_some() {
        return None;
    }
    super::open(&state.value)
}

fn restore(node: &mut Shared<Node>, losses: &mut Losses) -> bool {
    let state = match &node.kind {
        Kind::Reasoning(thought) => thought.sealed.as_ref(),
        // Responses checkpoints have their own envelope kind. Opening a reasoning signature
        // in its place would silently discard conversation history.
        Kind::Compaction(block) if node.layout(Protocol::Responses).is_none() => {
            block.sealed.as_ref()
        }
        _ => None,
    };
    if let Some(state) = state.and_then(returned) {
        if state.is_none() {
            losses.add(Owner::Node, None, "sealed");
            if matches!(node.kind, Kind::Reasoning(_)) {
                return false;
            }
        }
        match &mut node.kind {
            Kind::Reasoning(thought) => thought.sealed = state,
            Kind::Compaction(block) => block.sealed = state,
            _ => unreachable!(),
        }
    }
    if let Some(signature) = node.signature.as_ref().and_then(returned) {
        if signature.is_none() {
            losses.add(Owner::Node, None, "signature");
        }
        node.signature = signature;
    }
    if let Kind::ToolResult(result) = &node.kind
        && result.output.iter().any(|part| part.signature.is_some())
        && let Kind::ToolResult(result) = &mut node.kind
    {
        for part in &mut result.output {
            if let Some(signature) = part.signature.as_ref().and_then(returned) {
                if signature.is_none() {
                    losses.add(Owner::Node, None, "signature");
                }
                part.signature = signature;
            }
        }
    }
    true
}

pub(in crate::urp) fn open_history(nodes: &mut Vec<Shared<Node>>, losses: &mut Losses) {
    nodes.retain_mut(|node| restore(node, losses));
    // A client may move a thought's trailing state onto the next call. Only a foreign issuer
    // and a directly adjacent, unsigned thought in the same message make this unambiguous.
    let mut previous: Option<&mut Shared<Node>> = None;
    for node in nodes {
        if node
            .signature
            .as_ref()
            .is_some_and(|state| state.origin != Protocol::Gemini)
            && matches!(node.kind, Kind::ToolCall(_))
            && node.layout(Protocol::Gemini).is_some()
        {
            let state = node.signature.take();
            if let Some(last) = previous
                && last.msg.is_some()
                && last.msg == node.msg
                && let Kind::Reasoning(thought) = &mut last.kind
                && thought.sealed.is_none()
            {
                thought.sealed = state;
            } else {
                losses.add(Owner::Node, None, "signature");
            }
        }
        previous = Some(node);
    }
}
