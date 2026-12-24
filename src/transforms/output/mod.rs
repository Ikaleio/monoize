//! Runs a rule on the output of the model, the same way for a stream and for a complete response.
//!
//! A rule says what should happen to a node or to its words. This module does the rest: it drops the
//! later events of a node that is gone, joins what a rule held back, gives the pieces of a node that
//! was cut their own places, and keeps the final output equal to what the stream already showed.
//!
//! The layout of a frame describes the events in it. A batch whose events are others now loses it,
//! so an encoder never fills a layout that no longer fits.

mod chain;
mod edit;
mod enclose;
mod split;
mod step;
mod summarize;
mod words;

pub use split::Pieces;
pub use step::OutputStep;
pub use words::{Surface, Words, rewrite};

use crate::transforms::TransformError;
use crate::urp::{Head, Kind, Medium, Native, Node, Role, Sealed, ToolCall};

type Outcome<T> = Result<T, TransformError>;

/// What is known about a node when it starts. The content is not, so a rule cannot decide by it here
/// and then behave differently in a stream.
#[derive(Debug, Clone, Copy)]
pub struct Opening<'a> {
    pub kind: &'static str,
    pub role: &'a Role,
    /// The name of the tool that a call runs.
    pub name: Option<&'a str>,
    /// The hosted agent that writes the node.
    pub agent: Option<&'a str>,
}

impl<'a> Opening<'a> {
    pub fn of(node: &'a Node) -> Self {
        let name = match &node.kind {
            Kind::ToolCall(call) => Some(call.name.as_str()),
            Kind::ToolResult(result) => result.name.as_deref(),
            Kind::BuiltinCall(call) => Some(call.name.as_deref().unwrap_or(call.tool.as_str())),
            Kind::BuiltinResult(result) => Some(result.tool.as_str()),
            _ => None,
        };
        Self {
            kind: kind_name(&node.kind),
            role: &node.role,
            name,
            agent: node.agent.as_deref(),
        }
    }
}

/// The name of a kind for rules and scripts.
pub fn kind_name(kind: &Kind) -> &'static str {
    match kind {
        Kind::Text(_) => "text",
        Kind::Media(media) => match media.medium {
            Medium::Image => "image",
            Medium::Audio => "audio",
            Medium::Video => "video",
            Medium::Document => "document",
        },
        Kind::Refusal(_) => "refusal",
        Kind::Reasoning(_) => "reasoning",
        Kind::ToolCall(_) => "tool_call",
        Kind::ToolResult(_) => "tool_result",
        Kind::BuiltinCall(_) => "builtin_call",
        Kind::BuiltinResult(_) => "builtin_result",
        Kind::ConfigUpdate(_) => "config_update",
        Kind::Compaction(_) => "compaction",
        Kind::Empty => "empty",
        Kind::Opaque(_) => "opaque",
    }
}

/// What a rule wants to do with a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Keep,
    Drop,
    /// Change the words as they arrive, see [`OutputRule::words`].
    Edit,
    /// Like `Edit`, for the arguments of a call.
    EditArguments,
    /// Wait for the complete node, see [`OutputRule::whole`]. The client sees nothing of it until
    /// then.
    Hold,
    /// Cut the words of a text into several nodes as they arrive, see [`OutputRule::split`].
    Split,
    /// Write the words of a thought as text between two marks, through [`OutputRule::split`]. A
    /// thought without words stays. The client reads the text together with the nodes around it.
    /// So the thought ends when another node goes on, and what still comes of it waits until no
    /// other node is open.
    Enclose,
    /// Show raw reasoning as a summary.
    Summarize,
}

/// The part of a rule that changes a response, with its state for that one response.
pub trait OutputRule: Send {
    fn head(&mut self, _head: &mut Head) {}

    /// The layout of the response, or of one frame.
    fn layout(&mut self, _native: &mut Native) {}

    /// Changes what a call names. It sees a call before [`OutputRule::open`], and again whenever the
    /// provider repeats it.
    fn call(&mut self, _index: u32, _call: &mut ToolCall) {}

    /// Changes the state of a thought or the signature of a node, and returns whether to keep it. A
    /// stream can bring the state in fragments. The state of a compaction is conversation content
    /// and does not come here.
    fn seal(&mut self, _sealed: &mut Sealed) -> bool {
        true
    }

    fn open(&mut self, _index: u32, _opening: &Opening<'_>) -> Outcome<Verdict> {
        Ok(Verdict::Keep)
    }

    /// Changes the next words of a run, and returns whether the run now reads differently. It may
    /// hold back an end that it cannot judge yet.
    fn words(&mut self, _at: Words, _chunk: &mut String) -> Outcome<bool> {
        Ok(false)
    }

    /// Adds what [`OutputRule::words`] held back, once the run is complete. Returns the same.
    fn rest(&mut self, _at: Words, _chunk: &mut String) -> Outcome<bool> {
        Ok(false)
    }

    /// Cuts the next words of a run into pieces. It may hold back an end that it cannot judge yet.
    fn split(&mut self, _at: Words, _chunk: String, _pieces: &mut Pieces) -> Outcome<()> {
        Ok(())
    }

    /// Adds what [`OutputRule::split`] held back, once the node is complete or another one interrupts
    /// an enclosed thought.
    fn split_rest(&mut self, _node: u32, _pieces: &mut Pieces) -> Outcome<()> {
        Ok(())
    }

    /// Changes a complete node, and returns whether to keep it.
    fn whole(&mut self, _node: &mut Node) -> Outcome<bool> {
        Ok(true)
    }
}
