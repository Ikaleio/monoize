//! Reads the history of a client that got its answers in the form of
//! [`client_rules`](super::output::client_rules), and sends them back that way.

use super::markdown::{self, Addresses};
use super::think::Tags;
use super::wire::{DownstreamChatReasoningWire, ResolvedDownstreamWire};
use crate::transforms::output::Pieces;
use crate::urp::{Kind, MediaUse, Node, Request, Role};
use std::borrow::Borrow;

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
    let is_result = |node: &Node| all && matches!(node.kind, Kind::ToolResult(_));
    for node in nodes.iter_mut().filter(|node| is_result(node)) {
        if let Kind::ToolResult(result) = &mut node.kind {
            cut_texts(&mut result.output, &|_, text| {
                markdown::cut(text, addresses, MediaUse::Content)
            });
        }
    }
}

/// Replaces every text that `cut` finds something in.
fn cut_texts<N: Borrow<Node> + Into<Node> + From<Node>>(
    nodes: &mut Vec<N>,
    cut: &dyn Fn(&Role, &str) -> Option<Pieces>,
) {
    let pieces_of = |node: &Node| match &node.kind {
        Kind::Text(text) => cut(&node.role, &text.text),
        _ => None,
    };
    let mut from = 0;
    while let Some((at, pieces)) =
        (from..nodes.len()).find_map(|at| Some((at, pieces_of(nodes[at].borrow())?)))
    {
        let node: Node = nodes.remove(at).into();
        let role = node.role.clone();
        let mut made = pieces.of(node);
        for node in &mut made {
            node.role = role.clone();
        }
        from = at + made.len();
        nodes.splice(at..at, made.into_iter().map(N::from));
    }
}
