//! Reads the history of a client that got its answers in the form of
//! [`client_rules`](super::output::client_rules), and sends them back that way.

use super::markdown::{self, Addresses};
use super::think::Tags;
use super::wire::{DownstreamChatReasoningWire, ResolvedDownstreamWire};
use crate::transforms::output::Pieces;
use crate::urp::{Kind, MediaUse, Node, Request, Role};

pub fn read(request: &mut Request, wire: &ResolvedDownstreamWire) {
    let nodes = &mut request.input.nodes;
    // Thoughts come first, because an image inside a thought is none.
    if wire.chat_reasoning_wire == DownstreamChatReasoningWire::ThinkXml {
        let tags = Tags::new(&wire.chat_think_xml_tag);
        cut_texts(nodes, &|role, text| {
            (*role == Role::Assistant).then(|| tags.cut(text)).flatten()
        });
    }
    let all = wire.extract_markdown_images;
    if !all && !wire.assistant_images_to_markdown {
        return;
    }
    let addresses = match all {
        true => Addresses::Public,
        false => Addresses::Inline,
    };
    cut_texts(nodes, &|role, text| match role {
        Role::Assistant => markdown::cut(text, addresses, MediaUse::Markdown),
        _ if all => markdown::cut(text, addresses, MediaUse::Content),
        _ => None,
    });
    let results = nodes.iter_mut().filter_map(|node| match &mut node.kind {
        Kind::ToolResult(result) if all => Some(result),
        _ => None,
    });
    for result in results {
        cut_texts(&mut result.output, &|_, text| {
            markdown::cut(text, addresses, MediaUse::Content)
        });
    }
}

/// Replaces every text that `cut` finds something in.
fn cut_texts(nodes: &mut Vec<Node>, cut: &dyn Fn(&Role, &str) -> Option<Pieces>) {
    let pieces_of = |node: &Node| match &node.kind {
        Kind::Text(text) => cut(&node.role, &text.text),
        _ => None,
    };
    let mut from = 0;
    while let Some((at, pieces)) =
        (from..nodes.len()).find_map(|at| Some((at, pieces_of(&nodes[at])?)))
    {
        let node = nodes.remove(at);
        let role = node.role.clone();
        let mut made = pieces.of(node);
        for node in &mut made {
            node.role = role.clone();
        }
        from = at + made.len();
        nodes.splice(at..at, made);
    }
}
