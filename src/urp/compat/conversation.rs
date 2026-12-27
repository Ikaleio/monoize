//! Changes that a model or a channel needs in the conversation.

use crate::urp::{
    Kind, MediaUse, Medium, Message, Node, Protocol, Role, Shared, Source, Transcript,
    capabilities::SystemRoleWire,
};
use std::collections::{BTreeSet, HashMap, HashSet};

/// The calls of the client that no result answers. A result without an id answers the first call of
/// its name that is still open. A call that the model does not wait for can get its result later, so
/// it is not one of them.
pub fn unanswered_calls(nodes: &[Shared<Node>]) -> impl Iterator<Item = &Node> {
    unanswered(nodes).into_iter().map(|index| &*nodes[index])
}

fn unanswered(nodes: &[Shared<Node>]) -> BTreeSet<usize> {
    let mut answered: HashSet<&str> = HashSet::new();
    let mut by_name: HashMap<&str, usize> = HashMap::new();
    for node in nodes {
        if let Kind::ToolResult(result) = &node.kind {
            match (&result.call_id, &result.name) {
                (Some(id), _) => {
                    answered.insert(id);
                }
                (None, Some(name)) => *by_name.entry(name).or_default() += 1,
                (None, None) => {}
            }
        }
    }
    let mut is_open = |node: &Node| {
        let Kind::ToolCall(call) = &node.kind else {
            return false;
        };
        let id = call.call_id.as_deref();
        let has_result = id.is_some_and(|id| answered.contains(id))
            || by_name
                .get_mut(call.name.as_str())
                .is_some_and(|left| left.checked_sub(1).map(|less| *left = less).is_some());
        !has_result && !call.detached
    };
    let open = nodes.iter().enumerate().filter(|(_, node)| is_open(node));
    open.map(|(index, _)| index).collect()
}

/// Most providers reject a call without a result.
pub(super) fn drop_unanswered(nodes: &mut Vec<Shared<Node>>) {
    let open = unanswered(nodes);
    if open.is_empty() {
        return;
    }
    let mut index = 0;
    nodes.retain(|_| {
        index += 1;
        !open.contains(&(index - 1))
    });
}

pub(super) fn name_system_role(nodes: &mut [Shared<Node>], wire: SystemRoleWire) {
    let role = match wire {
        SystemRoleWire::System => Role::System,
        SystemRoleWire::Developer => Role::Developer,
    };
    for node in nodes {
        if matches!(node.role, Role::System | Role::Developer) && node.role != role {
            node.role = role.clone();
        }
    }
}

/// Adds a user turn after an answer, for a model that cannot go on from its own words.
pub(super) fn end_with_user(nodes: &mut Vec<Shared<Node>>, text: &str) {
    if nodes
        .last()
        .is_some_and(|last| last.role == Role::Assistant)
    {
        nodes.push(Node::text(Role::User, text).into());
    }
}

/// Puts neighbors of one role into one message, and their texts into one text.
pub(super) fn merge_roles(transcript: &mut Transcript) {
    let Transcript { messages, nodes } = transcript;
    let mut merged: Vec<Shared<Node>> = Vec::with_capacity(nodes.len());
    let mut nodes = std::mem::take(nodes).into_iter().peekable();
    while let Some(node) = nodes.next() {
        let Some(last) = merged.last_mut().filter(|last| fits(messages, last, &node)) else {
            merged.push(node);
            continue;
        };
        let mut node = node.into_inner();
        let ends_message = nodes.peek().is_none_or(|next| next.msg != node.msg);
        if node.msg != last.msg && ends_message {
            let left = node.msg.and_then(|id| messages.get_mut(id.0 as usize));
            let marker = left.and_then(|message| message.cache.take());
            node.cache = node.cache.or(marker);
        }
        node.msg = last.msg;
        if let Some(node) = join_text(last, node) {
            merged.push(node.into());
        }
    }
    transcript.nodes = merged;
}

/// Whether a node can go into the message of the one before it.
fn fits(messages: &[Shared<Message>], last: &Node, node: &Node) -> bool {
    // The members of a message have this order, whatever the order of the nodes is.
    let place = |node: &Node| match node.kind {
        Kind::Reasoning(_) => Some(0),
        Kind::Text(_) | Kind::Refusal(_) | Kind::Media(_) => Some(1),
        Kind::ToolCall(_) => Some(2),
        _ => None,
    };
    let in_order = place(last)
        .zip(place(node))
        .is_some_and(|(last, node)| last <= node);
    if !in_order || last.role != node.role || last.agent != node.agent {
        return false;
    }
    let message = |node: &Node| messages.get(node.msg?.0 as usize).map(|it| &**it);
    let kind = |message: Option<&Message>| {
        message.map_or((None, false), |message| {
            (message.phase.clone(), message.until_next_user)
        })
    };
    last.msg == node.msg
        || (kind(message(last)) == kind(message(node))
            // What follows a marker must not move in front of it.
            && message(last).is_none_or(|message| message.cache.is_none()))
}

/// Returns the node when its text has to stay apart.
fn join_text(last: &mut Shared<Node>, mut node: Node) -> Option<Node> {
    if last.cache.is_some() || last.signature.is_some() || node.signature.is_some() {
        return Some(node);
    }
    if !matches!(last.kind, Kind::Text(_)) {
        return Some(node);
    }
    let last = &mut **last;
    let (Kind::Text(text), Kind::Text(more)) = (&mut last.kind, &mut node.kind) else {
        return Some(node);
    };
    let offset = match more.citations.is_empty() {
        true => 0,
        false => text.text.chars().count() as u64,
    };
    text.text.push_str(&more.text);
    text.logprobs.append(&mut more.logprobs);
    for mut citation in more.citations.drain(..) {
        if let Some(span) = &mut citation.answer {
            span.start += offset;
            span.end += offset;
        }
        text.citations.push(citation);
    }
    last.cache = node.cache;
    None
}

/// Marks the images of answers as Markdown, for a Chat model that writes its own images that way.
pub(super) fn show_images_as_markdown(nodes: &mut [Shared<Node>]) {
    let is_drawn = |node: &Node| {
        node.role == Role::Assistant
            && matches!(&node.kind, Kind::Media(media)
                if media.medium == Medium::Image
                    && media.purpose == MediaUse::Content
                    && matches!(media.source, Source::Url { .. } | Source::Inline { .. }))
    };
    for node in nodes.iter_mut().filter(|node| is_drawn(node)) {
        if let Kind::Media(media) = &mut node.kind {
            media.purpose = MediaUse::Markdown;
        }
    }
}

/// Writes the thoughts of each answer into its text, for a Chat model that expects them there.
pub(super) fn enclose_thoughts(transcript: &mut Transcript, tag: &str) {
    let nodes = std::mem::take(&mut transcript.nodes);
    let is_native = |node: &Node| {
        let native = transcript
            .message(node)
            .and_then(|message| message.native.as_ref());
        native.is_some_and(|native| native.origin() == Protocol::ChatCompletion)
    };
    let mut written: Vec<Shared<Node>> = Vec::with_capacity(nodes.len());
    // The place of the thoughts of the current answer in `written`.
    let mut open: Option<usize> = None;
    for mut node in nodes {
        let continues = written.last().is_some_and(|last| {
            last.role == node.role
                && (last.msg == node.msg || !is_native(last) || !is_native(&node))
        });
        open = open.filter(|_| continues);
        let words = match &node.kind {
            Kind::Reasoning(thought) if node.role == Role::Assistant => {
                let parts = match thought.text.iter().any(|part| !part.text.is_empty()) {
                    true => &thought.text,
                    false => &thought.summary,
                };
                let parts: Vec<&str> = parts.iter().map(|part| part.text.as_str()).collect();
                parts.join("\n\n")
            }
            _ => String::new(),
        };
        if !words.is_empty() {
            let words = format!("<{tag}>{words}</{tag}>");
            match open.map(|at| &mut written[at].kind) {
                Some(Kind::Text(thoughts)) => thoughts.text.push_str(&words),
                _ => {
                    let mut thoughts = Node::text(Role::Assistant, words);
                    thoughts.msg = node.msg;
                    open = Some(written.len());
                    written.push(thoughts.into());
                }
            }
            continue;
        }
        // The first text of the answer takes the thoughts in.
        if let (Some(at), Kind::Text(_)) = (open, &node.kind) {
            let thoughts = written.remove(at).into_inner();
            if let (Kind::Text(text), Kind::Text(thoughts)) = (&mut node.kind, thoughts.kind) {
                let offset = thoughts.text.chars().count() as u64;
                text.text.insert_str(0, &thoughts.text);
                let spans = text.citations.iter_mut();
                for span in spans.filter_map(|citation| citation.answer.as_mut()) {
                    span.start += offset;
                    span.end += offset;
                }
            }
            open = None;
            written.push(node);
            continue;
        }
        let follows_thought = written
            .last()
            .is_some_and(|last| matches!(last.kind, Kind::Reasoning(_)));
        if !follows_thought && let Kind::Reasoning(thought) = &mut node.kind {
            thought.continues = false;
        }
        written.push(node);
    }
    transcript.nodes = written;
}
