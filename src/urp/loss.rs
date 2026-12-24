//! What a request cannot say in the protocol of its target.
//!
//! - A control that the target has no member for is left out and listed in [`Losses`]. So is
//!   opaque reasoning state, which only the provider that wrote it can read.
//! - Conversation content, or a reference to it, is never left out. The encoder returns
//!   [`Unsupported`], and the gateway tries another channel.
//! - The trace of a web search is a loss, because the tool itself crosses protocols and its answer
//!   and citations stay. In a response, so is the trace of any other provider tool, because the
//!   client has already paid for the answer.
//!
//! An encoder destructures typed structs without `..`. A new field then does not compile until
//! each encoder writes it or lists it here.

use super::{
    Kind, Media, Native, Node, Protocol, Request, Source, Tool, ToolChange, ToolEntry, ToolSpec,
};
use crate::error::AppError;
use axum::http::StatusCode;
use std::collections::{BTreeMap, BTreeSet};

/// A member that did not reach the target. It names no value, because the list goes into logs.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Loss {
    pub owner: Owner,
    /// The protocol whose native name `path` is, or `None` for a URP field.
    pub origin: Option<Protocol>,
    /// Such as `thinking.block_binding` or `top_k`.
    pub path: String,
}

/// The part of the request that held the member.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Owner {
    Request,
    Tool,
    Message,
    Node,
}

/// Every [`Loss`] of one conversion, with the number of times it occurred.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Losses(BTreeMap<Loss, u32>);

impl Losses {
    /// Starts the list with every native member of the request that an encoder for `target` cannot
    /// read. The encoder adds the typed fields that it has no member for.
    pub fn of(request: &Request, target: Protocol) -> Self {
        let mut losses = Self(BTreeMap::new());
        losses.add_layout(Owner::Request, &request.native, target);
        losses.add_tools(&request.tools, target);
        let nodes = &request.input.nodes;
        // A message without nodes was deleted, and nothing of it is missed.
        let live: BTreeSet<_> = nodes.iter().filter_map(|node| node.msg).collect();
        for message in live
            .iter()
            .filter_map(|id| request.input.messages.get(id.0 as usize))
        {
            losses.add_layout(Owner::Message, &message.native, target);
        }
        losses.add_nodes(nodes, target);
        losses
    }

    pub fn add(&mut self, owner: Owner, origin: Option<Protocol>, path: impl Into<String>) {
        let path = path.into();
        *self
            .0
            .entry(Loss {
                owner,
                origin,
                path,
            })
            .or_default() += 1;
    }

    /// Adds what another part of the same request lost.
    pub fn merge(&mut self, part: &Losses) {
        for (loss, count) in &part.0 {
            *self.0.entry(loss.clone()).or_default() += count;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Loss, u32)> {
        self.0.iter().map(|(loss, count)| (loss, *count))
    }

    fn add_nodes(&mut self, nodes: &[Node], target: Protocol) {
        for node in nodes {
            self.add_layout(Owner::Node, &node.native, target);
            match &node.kind {
                Kind::Text(text) => {
                    for citation in &text.citations {
                        self.add_layout(Owner::Node, &citation.native, target);
                    }
                }
                Kind::Reasoning(reasoning) => {
                    for part in reasoning.text.iter().chain(&reasoning.summary) {
                        self.add_layout(Owner::Node, &part.native, target);
                    }
                }
                Kind::ToolResult(result) => self.add_nodes(&result.output, target),
                Kind::Media(media) => self.add_media(media, target),
                Kind::ConfigUpdate(update) => self.add_changes(update.tools.as_slice(), target),
                Kind::Compaction(compaction) => self.add_changes(&compaction.tool_changes, target),
                Kind::Refusal(_)
                | Kind::ToolCall(_)
                | Kind::BuiltinCall(_)
                | Kind::BuiltinResult(_)
                | Kind::Empty
                | Kind::Opaque(_) => {}
            }
        }
    }

    fn add_media(&mut self, media: &Media, target: Protocol) {
        if let Source::Blocks { blocks } = &media.source {
            self.add_nodes(blocks, target);
        }
    }

    fn add_changes(&mut self, changes: &[ToolChange], target: Protocol) {
        for change in changes {
            let (ToolChange::Replace { tools: entries } | ToolChange::Edit { add: entries, .. }) =
                change;
            for entry in entries {
                if let ToolEntry::Define(tool) = entry {
                    self.add_tools(std::slice::from_ref(tool), target);
                }
            }
        }
    }

    fn add_tools(&mut self, tools: &[Tool], target: Protocol) {
        for tool in tools {
            self.add_layout(Owner::Tool, &tool.native, target);
            if let ToolSpec::Namespace { tools } = &tool.spec {
                self.add_tools(tools, target);
            }
        }
    }

    fn add_layout(&mut self, owner: Owner, native: &Option<Native>, target: Protocol) {
        let Some(native) = native.as_ref().filter(|n| n.origin() != target) else {
            return;
        };
        for (path, _) in native.unknown() {
            self.add(owner, Some(native.origin()), path);
        }
    }
}

/// Conversation content that the target cannot carry. Another channel may be able to.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{} cannot carry {what} of this conversation", target.as_str())]
pub struct Unsupported {
    pub target: Protocol,
    /// Such as `a video` or `previous_id`. The client sees it.
    pub what: &'static str,
}

impl From<Unsupported> for AppError {
    fn from(error: Unsupported) -> Self {
        let mut app = AppError::new(
            StatusCode::BAD_REQUEST,
            "unsupported_content",
            error.to_string(),
        );
        app.target_capability = true;
        app
    }
}
