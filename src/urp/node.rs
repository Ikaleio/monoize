//! The flat conversation.

use super::{
    BuiltinCall, BuiltinResult, Compaction, ConfigUpdate, Layout, Media, Native, Opaque, Protocol,
    Reasoning, Refusal, Sealed, Shared, Source, Text, ToolCall, ToolResult, ToolSyntax, is_false,
};
use serde::{Deserialize, Serialize};
use std::hash::{Hash, Hasher};

/// Index of a [`Message`] in the transcript that holds the node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MessageId(pub u32);

/// An ordered conversation: flat nodes, and the native messages they came from.
///
/// One native arrangement has exactly one node sequence:
/// - Instructions come first. The nodes of one message are adjacent.
/// - An element of a native list, such as a part, a block or an output item, is one node, also
///   when its text is empty.
/// - A member with a bare value, such as the `content` string of a Chat message, is one node. An
///   empty string, `null` and an absent member are no node.
/// - Reasoning is the exception: an empty string is a node, because it tells the client that the
///   model is thinking.
/// - Members of one object have no order of their own. Their nodes follow each other as reasoning,
///   content, refusal, media, tool calls, config updates. This holds for a stream too, where
///   fragments of two members may alternate: each member still becomes one node.
/// - The answer in a Chat, Messages or Gemini response is one message.
/// - A message that yields no node at all gets one [`Kind::Empty`].
/// - In a Gemini stream, adjacent text fragments of one kind are one node. So are adjacent fragments
///   of raw audio with one media type, such as `audio/L16`, because they are one recording. A part
///   with a signature is always a node of its own, because the provider checks the signature
///   against that part.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Transcript {
    /// A message without nodes was deleted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub messages: Vec<Shared<Message>>,
    pub nodes: Vec<Shared<Node>>,
}

/// A native object that held one or more nodes, such as a Chat message or a Responses `message`
/// item. It never decides how another protocol groups those nodes.
#[derive(Debug, Clone, Default, PartialEq, Hash, Serialize, Deserialize)]
pub struct Message {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Place::is_conversation")]
    pub place: Place,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<Phase>,
    /// The model sees the message only until the next user turn. An encoder for a protocol that
    /// has no such messages leaves out an expired one, see [`Transcript::is_expired`].
    #[serde(default, skip_serializing_if = "is_false")]
    pub until_next_user: bool,
    /// A marker on the message object itself, after its last node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache: Option<CacheBreakpoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native: Option<Native>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    #[default]
    Conversation,
    /// The top-level `instructions`, `system` or `systemInstruction` member. It applies to this
    /// request only and never enters stored history.
    Instructions,
}

impl Place {
    fn is_conversation(&self) -> bool {
        *self == Self::Conversation
    }
}

open_enum! {
    /// What an assistant message is for.
    Phase {
        Commentary = "commentary",
        FinalAnswer = "final_answer",
    }
}

open_enum! {
    /// Who wrote a node, which is not always the role of its native message:
    /// - `Tool` for a tool result and everything in it, also inside a Messages user message.
    /// - `Assistant` for reasoning, calls, refusals, compactions and results of provider tools.
    /// - `System` for top-level instructions and for a config update that names no role.
    /// - `User` for any other request item without a role.
    ///
    /// An encoder writes `Developer` as `System` where the protocol has no such role, and lists
    /// the loss. It returns [`Unsupported`](super::Unsupported) for `Other`.
    Role {
        System = "system",
        Developer = "developer",
        User = "user",
        Assistant = "assistant",
        Tool = "tool",
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The message this node came from. A node without one starts wherever the encoder puts it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub msg: Option<MessageId>,
    pub role: Role,
    /// Path of the hosted agent that produced the node, such as `/root/reviewer`. Text of a
    /// subagent is not part of the answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache: Option<CacheBreakpoint>,
    /// Provider state bound to this node, such as a Gemini `thoughtSignature`. A reasoning node
    /// keeps its own in [`Reasoning::sealed`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<Sealed>,
    pub kind: Kind,
    /// Set by [`Node::with_native`] and read by [`Node::layout`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native: Option<Native>,
}

#[derive(Debug, Clone, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Text(Text),
    Media(Box<Media>),
    Refusal(Refusal),
    Reasoning(Reasoning),
    /// A call that the client runs. In Messages, every `tool_use` block.
    ToolCall(ToolCall),
    ToolResult(ToolResult),
    /// A call to a tool that the provider defined. An image generation call is one until its
    /// image arrives, and [`Kind::Media`] from then on.
    BuiltinCall(BuiltinCall),
    BuiltinResult(BuiltinResult),
    /// A change of tools or controls in the middle of a conversation.
    ConfigUpdate(Box<ConfigUpdate>),
    Compaction(Compaction),
    /// The content of a message that has none, so that the message keeps its place.
    Empty,
    /// A native object of one protocol that URP has no kind for.
    Opaque(Opaque),
}

/// What the layout of a node was written for. A transform that turns a node into something else
/// leaves a layout that no longer fits, and the encoder then writes the node from scratch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    Text,
    MediaUrl,
    MediaInline,
    MediaFile,
    MediaText,
    MediaBlocks,
    Refusal,
    Reasoning,
    FunctionCall,
    CustomCall,
    ToolResult,
    BuiltinCall,
    BuiltinResult,
    ConfigUpdate,
    Compaction,
    Empty,
    Opaque,
}

impl Kind {
    pub fn shape(&self) -> Shape {
        match self {
            Self::Text(_) => Shape::Text,
            Self::Media(media) => match media.source {
                Source::Url { .. } => Shape::MediaUrl,
                Source::Inline { .. } => Shape::MediaInline,
                Source::File { .. } => Shape::MediaFile,
                Source::Text { .. } => Shape::MediaText,
                Source::Blocks { .. } => Shape::MediaBlocks,
            },
            Self::Refusal(_) => Shape::Refusal,
            Self::Reasoning(_) => Shape::Reasoning,
            Self::ToolCall(call) => match call.syntax {
                ToolSyntax::Function => Shape::FunctionCall,
                ToolSyntax::Custom => Shape::CustomCall,
            },
            Self::ToolResult(_) => Shape::ToolResult,
            Self::BuiltinCall(_) => Shape::BuiltinCall,
            Self::BuiltinResult(_) => Shape::BuiltinResult,
            Self::ConfigUpdate(_) => Shape::ConfigUpdate,
            Self::Compaction(_) => Shape::Compaction,
            Self::Empty => Shape::Empty,
            Self::Opaque(_) => Shape::Opaque,
        }
    }
}

/// The end of a reusable prompt prefix. The layout of the owner records the native marker name
/// and any member other than `ttl`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CacheBreakpoint {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl: Option<String>,
    /// Set by a gateway rule, which may also move or drop the marker. It never crosses a trust
    /// boundary, so a client cannot claim it.
    #[serde(skip)]
    pub managed: bool,
}

impl Node {
    pub fn new(role: Role, kind: Kind) -> Self {
        Self {
            id: None,
            msg: None,
            role,
            agent: None,
            cache: None,
            signature: None,
            kind,
            native: None,
        }
    }

    pub fn text(role: Role, text: impl Into<String>) -> Self {
        Self::new(
            role,
            Kind::Text(Text {
                text: text.into(),
                ..Text::default()
            }),
        )
    }

    /// Attaches the layout of the native object that the node was read from.
    pub fn with_native(mut self, origin: Protocol, layout: Layout) -> Self {
        self.native = Some(Native::of_node(origin, self.kind.shape(), layout));
        self
    }

    /// The layout, for the codec of the protocol that wrote it, while it still fits the node.
    pub fn layout(&self, reader: Protocol) -> Option<&Layout> {
        self.native.as_ref()?.node_layout(reader, self.kind.shape())
    }

    /// Like [`Node::layout`], for an encoder that fills it. Empty when there is none.
    pub fn take_layout(&mut self, reader: Protocol) -> Layout {
        let shape = self.kind.shape();
        self.native
            .take()
            .and_then(|native| native.into_node_layout(reader, shape))
            .unwrap_or_default()
    }

    /// Replaces the words of a text or refusal node, and drops what was computed from the old
    /// ones. Returns whether the node has words.
    pub fn set_text(&mut self, text: String) -> bool {
        match &mut self.kind {
            Kind::Text(node) => {
                node.text = text;
                node.logprobs.clear();
                for citation in &mut node.citations {
                    citation.answer = None;
                }
            }
            Kind::Refusal(node) => {
                node.text = text;
                node.logprobs.clear();
            }
            _ => return false,
        }
        self.signature = None;
        true
    }

    /// Takes the state that `issuer` sent in a part of its own, wherever a client put it.
    pub(crate) fn take_lone_state(&mut self, issuer: Protocol) -> Option<Sealed> {
        let sealed = match &mut self.kind {
            Kind::Reasoning(thought) => &mut thought.sealed,
            _ => &mut self.signature,
        };
        sealed.take_if(|sealed| sealed.alone && sealed.origin == issuer)
    }

    /// Whether the node is state that came alone, and has nothing to show.
    pub(crate) fn is_lone_state(&self) -> bool {
        matches!(&self.kind, Kind::Reasoning(thought)
            if thought.text.is_empty()
                && thought.summary.is_empty()
                && thought.sealed.as_ref().is_some_and(|sealed| sealed.alone))
    }
}

impl Hash for Node {
    /// Leaves out the number of the message, which depends on what the conversation has in front.
    fn hash<H: Hasher>(&self, state: &mut H) {
        let Self {
            id,
            msg: _,
            role,
            agent,
            cache,
            signature,
            kind,
            native,
        } = self;
        (id, role, agent, cache, signature, kind, native).hash(state);
    }
}

impl Transcript {
    pub fn new(
        messages: impl IntoIterator<Item = Message>,
        nodes: impl IntoIterator<Item = Node>,
    ) -> Self {
        Self {
            messages: messages.into_iter().map(Shared::from).collect(),
            nodes: nodes.into_iter().map(Shared::from).collect(),
        }
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Node> + ExactSizeIterator + Clone {
        self.nodes.iter().map(|node| &**node)
    }

    /// Opens a message for the nodes that follow.
    pub fn open(&mut self, message: Message) -> MessageId {
        let id = MessageId(self.messages.len() as u32);
        self.messages.push(message.into());
        id
    }

    /// Adds a message with its nodes.
    pub fn add(&mut self, message: Message, nodes: impl IntoIterator<Item = Node>) -> MessageId {
        let id = self.open(message);
        self.nodes.extend(nodes.into_iter().map(|mut node| {
            node.msg = Some(id);
            Shared::from(node)
        }));
        id
    }

    pub fn message(&self, node: &Node) -> Option<&Message> {
        self.messages
            .get(node.msg?.0 as usize)
            .map(|message| &**message)
    }

    /// How many nodes are top-level instructions. They come first.
    pub fn instructions(&self) -> usize {
        self.nodes.partition_point(|node| {
            let message = self.message(node);
            message.is_some_and(|message| message.place == Place::Instructions)
        })
    }

    /// Inserts a node without tearing a message apart. Between two nodes of one message, the new
    /// node joins that message if the roles agree. Otherwise the later nodes get a new message.
    /// Next to top-level instructions, a node with their role joins them, and any other one goes
    /// behind them.
    pub fn insert(&mut self, mut at: usize, mut node: Node) {
        let instructions = self.instructions();
        if instructions > 0 && at <= instructions {
            if matches!(node.role, Role::System | Role::Developer) {
                node.msg = self.nodes[at.saturating_sub(1)].msg;
                self.nodes.insert(at, node.into());
                return;
            }
            at = instructions;
        }
        let left = at.checked_sub(1).map(|left| &self.nodes[left]);
        let split = left
            .zip(self.nodes.get(at))
            .filter(|(left, right)| left.msg.is_some() && left.msg == right.msg)
            .map(|(left, right)| (left.msg, left.role == node.role || right.role == node.role));
        node.msg = None;
        match split {
            Some((msg, true)) => node.msg = msg,
            Some((msg, false)) => {
                let tail = self.open(Message::default());
                for later in self.nodes[at..]
                    .iter_mut()
                    .take_while(|later| later.msg == msg)
                {
                    later.msg = Some(tail);
                }
            }
            None => {}
        }
        self.nodes.insert(at, node.into());
    }

    /// Whether a message with [`Message::until_next_user`] is past its turn.
    pub fn is_expired(&self, id: MessageId) -> bool {
        self.messages
            .get(id.0 as usize)
            .is_some_and(|message| message.until_next_user)
            && self
                .nodes
                .iter()
                .rev()
                .take_while(|node| node.msg != Some(id))
                .any(|node| matches!(node.role, Role::User | Role::Tool))
    }

    /// Takes the conversation from the node `at` on, which has to start a message or have none.
    /// [`Transcript::append`] puts it back.
    pub fn split_off(&mut self, at: usize) -> Transcript {
        let mut later = Transcript {
            messages: Vec::new(),
            nodes: self.nodes.split_off(at),
        };
        let mut open = None;
        for node in &mut later.nodes {
            let Some(id) = node.msg else { continue };
            if open.replace(id) != Some(id) {
                let message = self.messages.get(id.0 as usize);
                later.messages.push(message.cloned().unwrap_or_default());
            }
            let number = MessageId(later.messages.len() as u32 - 1);
            if id != number {
                node.msg = Some(number);
            }
        }
        let last = self.nodes.iter().filter_map(|node| node.msg).max();
        self.messages
            .truncate(last.map_or(0, |id| id.0 as usize + 1));
        later
    }

    /// Takes out nodes that keep the numbers of their messages, so that whoever shares the nodes can
    /// go on doing so. Neither end of the range may stand inside a message.
    pub(crate) fn extract(&mut self, range: std::ops::Range<usize>) -> Transcript {
        Transcript {
            messages: self.messages.clone(),
            nodes: self.nodes.drain(range).collect(),
        }
    }

    /// Adds a later part of the same conversation.
    pub fn append(&mut self, mut later: Transcript) {
        later.shift_messages(0, self.messages.len() as u32);
        self.messages.append(&mut later.messages);
        self.nodes.append(&mut later.nodes);
    }

    /// Names every message by a number that counts from `to` instead of `from`.
    pub(crate) fn shift_messages(&mut self, from: u32, to: u32) {
        if from == to {
            return;
        }
        for node in &mut self.nodes {
            if let Some(MessageId(id)) = node.msg {
                node.msg = Some(MessageId(id - from + to));
            }
        }
    }

    /// Closes a message that got no node of its own with an empty one.
    pub fn close(&mut self, id: MessageId, role: Role) {
        if self.nodes.last().is_none_or(|last| last.msg != Some(id)) {
            let mut node = Node::new(role, Kind::Empty);
            node.msg = Some(id);
            self.nodes.push(node.into());
        }
    }

    /// The native messages in order, for the encoder of the protocol that wrote them. Nodes
    /// without a message form a run of their own.
    pub fn runs(&self) -> impl Iterator<Item = (Option<&Message>, &[Shared<Node>])> {
        self.nodes
            .chunk_by(|left, right| left.msg == right.msg)
            .map(|run| (self.message(&run[0]), run))
    }
}
