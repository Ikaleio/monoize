//! A response in pieces.
//!
//! - `Start`, then nodes, then exactly one `Done` or `Error`. Only an opaque event or an `Error`
//!   may come before `Start`.
//! - Each node has one `NodeStart`, any number of `NodeDelta`, and one `NodeDone` under the same
//!   index. Several nodes may be open at once. A transform that drops a node leaves a gap in the
//!   indices.
//! - An encoder sends the start of a reasoning node at once, also when it holds no text. It is the
//!   only sign that the model is thinking, and a client that gets nothing looks frozen. A node that
//!   ends without text is closed like any other.
//! - A response that failed ends in `Done` with [`Status::Failed`](super::Status), after every
//!   node was closed. `Error` means that the stream itself broke, and may leave nodes open.

use super::{
    ApiError, Citation, End, Generated, Head, Message, MessageId, Native, Node, Protocol, Sealed,
    Source, TokenLogprob, Usage,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StreamEvent {
    /// The native frame that this event came in. Absent for an event that the gateway made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<Frame>,
    pub kind: EventKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    /// Position of the frame in the upstream stream. Events that share it came in one frame, and
    /// stay together until an encoder has written them.
    pub seq: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Only on the first event of the frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native: Option<Native>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    Start {
        head: Box<Head>,
    },
    /// The provider sent the response object again before the end. The new head replaces the
    /// earlier one, for example after another model took over.
    Progress {
        head: Box<Head>,
    },
    MessageStart {
        id: MessageId,
        message: Box<Message>,
    },
    /// The final state of a message object, after its nodes.
    MessageDone {
        id: MessageId,
        message: Box<Message>,
    },
    /// `node` holds what is known so far. Later deltas add to it.
    NodeStart {
        index: u32,
        node: Box<Node>,
    },
    NodeDelta {
        index: u32,
        delta: Delta,
    },
    /// The complete node, which replaces the sum of its deltas. Its kind is that of `NodeStart`,
    /// except for an image generation call that ends as media.
    NodeDone {
        index: u32,
        node: Box<Node>,
    },
    /// Facts about a text node that arrived after its `NodeDone`.
    NodeAmend {
        index: u32,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        citations: Vec<Citation>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        logprobs: Vec<TokenLogprob>,
    },
    /// Totals so far. Each one replaces the one before.
    Usage {
        usage: Box<Usage>,
    },
    /// The authoritative output, in the order of a complete response, which may differ from the
    /// order in which the nodes started. It wins over every earlier event.
    Done {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        messages: Vec<Message>,
        output: Vec<StreamedNode>,
        end: Box<End>,
    },
    Error {
        error: Box<ApiError>,
    },
    /// A frame that only repeats what earlier events said, such as `response.output_text.done`.
    /// Its layout has holes where the repeated values were. An encoder for the same protocol fills
    /// them from the nodes it already wrote, and any other one skips the event.
    Echo {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        index: Option<u32>,
    },
    /// A native event that URP has no kind for. Only an encoder for `origin` may write it.
    Opaque {
        origin: Protocol,
        name: String,
        data: Value,
    },
}

impl StreamEvent {
    pub fn new(kind: EventKind) -> Self {
        Self { frame: None, kind }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StreamedNode {
    /// The index of the `NodeStart` that announced the node. Absent for a node that first
    /// appears at the end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<u32>,
    pub node: Node,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Delta {
    /// More text of a text or refusal node.
    Text {
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        logprobs: Vec<TokenLogprob>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        citations: Vec<Citation>,
    },
    /// More reasoning. An empty text opens the part, or only says that the model still thinks.
    Reasoning {
        surface: ReasoningSurface,
        /// Position of the part in `Reasoning::text` or `Reasoning::summary`.
        part: u32,
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        logprobs: Vec<TokenLogprob>,
    },
    /// The provider closed a reasoning part before the node ended.
    ReasoningPartDone {
        surface: ReasoningSurface,
        part: u32,
    },
    /// State of a reasoning or compaction node.
    Sealed {
        sealed: Sealed,
        /// `sealed` replaces earlier fragments instead of following them.
        #[serde(default, skip_serializing_if = "super::is_false")]
        complete: bool,
    },
    /// Replaces the signature of the node.
    Signature {
        signature: Sealed,
    },
    /// More argument text of a tool call or a built-in call.
    Arguments {
        text: String,
    },
    /// A preview of an image, which replaces the preview before it.
    Preview {
        index: u32,
        source: Source,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        media_type: Option<String>,
    },
    /// The next piece of a recording, as Base64 that is complete in itself. The bytes follow each
    /// other, the Base64 texts do not.
    Recording {
        data: String,
    },
    Transcript {
        text: String,
    },
    /// Facts about generated media that arrived on their own. Absent members stay as they were.
    Generated {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        generated: Box<Generated>,
    },
    /// Replaces the summary of a compaction node.
    Summary {
        text: String,
    },
    /// Progress of a node that only its own protocol can express, such as a search status.
    Opaque {
        origin: Protocol,
        name: String,
        data: Value,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningSurface {
    Text,
    Summary,
}
