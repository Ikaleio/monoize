//! What a node holds.

use super::{
    Native, Node, Protocol, ReasoningConfig, ResponseFormat, Tool, ToolRef, UsageIteration,
    is_false,
};
use serde::{Deserialize, Serialize};
use serde_json::{Number, Value};

/// Change the words with [`Node::set_text`], which also drops what no longer fits them.
#[derive(Debug, Clone, Default, PartialEq, Hash, Serialize, Deserialize)]
pub struct Text {
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub citations: Vec<Citation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub logprobs: Vec<TokenLogprob>,
}

#[derive(Debug, Clone, Default, PartialEq, Hash, Serialize, Deserialize)]
pub struct Refusal {
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub logprobs: Vec<TokenLogprob>,
}

#[derive(Debug, Clone, PartialEq, Hash, Serialize, Deserialize)]
pub struct TokenLogprob {
    pub chosen: TokenScore,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub top: Vec<TokenScore>,
}

#[derive(Debug, Clone, PartialEq, Hash, Serialize, Deserialize)]
pub struct TokenScore {
    pub token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_id: Option<u64>,
    /// Absent when the provider sent none, also when they would equal `token`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<Vec<u8>>,
    pub logprob: Number,
}

#[derive(Debug, Clone, PartialEq, Hash, Serialize, Deserialize)]
pub struct Citation {
    pub source: CitationSource,
    /// Unicode scalar offsets into the text of the owning node, with an exclusive end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Span>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cited_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native: Option<Native>,
}

/// A point in the text has equal ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Span {
    pub start: u64,
    pub end: u64,
}

#[derive(Debug, Clone, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CitationSource {
    Url {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    /// A document of the request, by its position.
    Document {
        index: u64,
        unit: DocumentUnit,
        span: Span,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file_id: Option<String>,
    },
    File {
        file_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        filename: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        container_id: Option<String>,
    },
    /// Another protocol leaves the citation out and lists the loss.
    Opaque { origin: Protocol, body: Value },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocumentUnit {
    /// From 0.
    Character,
    /// From 1.
    Page,
    /// From 0.
    Block,
}

/// An image, a recording, a video or a document.
#[derive(Debug, Clone, PartialEq, Hash, Serialize, Deserialize)]
pub struct Media {
    pub medium: Medium,
    pub source: Source,
    /// With its parameters, such as `audio/pcm;rate=24000`. Absent when neither the wire nor the
    /// bytes tell. A codec never makes one up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    /// The title of a document, or the alternative text of a Markdown image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Background that the provider gives to the model with a document.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    /// Requested input resolution.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "MediaUse::is_content")]
    pub purpose: MediaUse,
    /// Present when the model made this media as output, also when a client sends it back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generated: Option<Generated>,
    /// An intermediate result that belongs to the reasoning, not to the answer.
    #[serde(default, skip_serializing_if = "is_false")]
    pub thought: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Medium {
    Image,
    Audio,
    Video,
    Document,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaUse {
    #[default]
    Content,
    /// Written as a Markdown image inside the text of a message, between the text nodes around
    /// it. A codec makes one only when the channel asks for it, and otherwise keeps the text whole.
    Markdown,
    /// The image to edit, when the request holds other images too. At most one.
    EditBase,
    EditMask,
    /// A mask that marks the edited area in white instead of by transparency.
    EditMaskWhite,
    EditMarkup,
}

impl MediaUse {
    fn is_content(&self) -> bool {
        *self == Self::Content
    }
}

#[derive(Debug, Clone, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// An address that anyone can open. A `data:` URL is [`Source::Inline`], and an address that
    /// only its provider can open is [`Source::File`].
    Url { url: String },
    /// Standard padded Base64.
    Inline { data: String },
    /// A file that a provider stores, by its id or its private address.
    File { id: String, scope: FileScope },
    /// The text of a document.
    Text { text: String },
    /// The content blocks of a Messages document.
    Blocks { blocks: Vec<Node> },
}

/// Where a stored file exists. A file reference is valid only inside this scope.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FileScope {
    pub protocol: Protocol,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_scope: Option<String>,
}

impl FileScope {
    /// The scope of a file that a client names itself. The gateway adds the channel later.
    pub fn new(protocol: Protocol) -> Self {
        Self {
            protocol,
            provider_id: None,
            channel_id: None,
            credential_scope: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Hash, Serialize, Deserialize)]
pub struct Generated {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revised_prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_format: Option<String>,
    /// Words of generated speech.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript: Option<String>,
    /// Unix seconds after which the provider forgets the media.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    /// The model run that wrote an SVG, which is billed on top of the image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub svg_usage: Option<Box<UsageIteration>>,
}

/// State that only its issuer can read, such as a signature or encrypted reasoning. It outlives a
/// trip through a client of another protocol, so it names the issuer. An encoder leaves the state
/// of another issuer out and lists the loss.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Sealed {
    pub value: String,
    pub origin: Protocol,
    /// The model that issued the state, when the gateway knows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The format name that an aggregator gives the state, such as `anthropic-claude-v1`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// The state came in a part without content. Its issuer wants it back like that, and not as the
    /// signature of the node next to it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub alone: bool,
    /// The issuer signs a text entry rather than replacing it with encrypted content.
    #[serde(default, skip_serializing_if = "is_false")]
    pub signs_text: bool,
}

impl Sealed {
    pub fn new(origin: Protocol, value: String) -> Self {
        Self {
            value,
            origin,
            model: None,
            format: None,
            alone: false,
            signs_text: false,
        }
    }
}

/// A thought, also one without any text. See the module of [`StreamEvent`](super::StreamEvent).
#[derive(Debug, Clone, Default, PartialEq, Hash, Serialize, Deserialize)]
pub struct Reasoning {
    /// Raw reasoning, by native part.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub text: Vec<ReasoningText>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub summary: Vec<ReasoningText>,
    /// The signature or the encrypted form of the thought.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sealed: Option<Sealed>,
    /// Scores of the raw reasoning.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub logprobs: Vec<TokenLogprob>,
    /// The provider withheld the text.
    #[serde(default, skip_serializing_if = "is_false")]
    pub redacted: bool,
    /// The provider calls `summary` its thinking, as Messages does.
    #[serde(default, skip_serializing_if = "is_false")]
    pub summary_is_thinking: bool,
    /// Another surface of the thought in the previous reasoning node, such as its signature in a
    /// separate Chat `reasoning_details` entry.
    #[serde(default, skip_serializing_if = "is_false")]
    pub continues: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Hash, Serialize, Deserialize)]
pub struct ReasoningText {
    pub text: String,
    /// The part object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native: Option<Native>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolSyntax {
    /// Arguments are JSON text under a schema.
    #[default]
    Function,
    /// Arguments are free text.
    Custom,
}

/// What asked for a tool call.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Caller {
    Model,
    /// Code that the model wrote and the provider runs, in the built-in call `call_id`.
    Program {
        call_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Hash, Serialize, Deserialize)]
pub struct ToolCall {
    /// Absent when the native call has none. The result then belongs to the earliest open call of
    /// the same name. Only an encoder that needs an id makes one up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    #[serde(default)]
    pub syntax: ToolSyntax,
    /// Absent when the native call leaves the member out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arguments: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<Caller>,
    /// The model goes on without waiting for the result.
    #[serde(default, skip_serializing_if = "is_false")]
    pub detached: bool,
}

#[derive(Debug, Clone, PartialEq, Hash, Serialize, Deserialize)]
pub struct ToolResult {
    /// Absent when the call has none, and for context that a client labels as tool output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    #[serde(default)]
    pub syntax: ToolSyntax,
    /// Always set for [`ToolStatus::Failed`]. An encoder without such a flag says it in the output.
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_error: bool,
    /// Absent when the protocol has no partial results, which means the result is final.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<ToolStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<Caller>,
    /// Text, media and opaque nodes with the role `Tool` and no message. A structured result is one
    /// text node with its JSON text.
    pub output: Vec<Node>,
}

open_enum! {
    ToolStatus {
        /// The tool still runs, and another result for the same call follows.
        Running = "running",
        Completed = "completed",
        Incomplete = "incomplete",
        Failed = "failed",
    }
}

open_enum! {
    /// A tool that providers define, whatever the version in its native name.
    BuiltinTool {
        WebSearch = "web_search",
        WebFetch = "web_fetch",
        XSearch = "x_search",
        FileSearch = "file_search",
        CodeExecution = "code_execution",
        /// A program that calls other tools.
        Program = "program",
        Shell = "shell",
        ApplyPatch = "apply_patch",
        TextEditor = "text_editor",
        Computer = "computer",
        ImageGeneration = "image_generation",
        Video = "video",
        Maps = "maps",
        Retrieval = "retrieval",
        Mcp = "mcp",
        ToolSearch = "tool_search",
        /// Work with other agents, such as spawning one or asking an advisor.
        Agent = "agent",
        Clock = "clock",
        Memory = "memory",
        Browser = "browser",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Executor {
    Provider,
    Client,
}

/// A provider search. The call owns inline results, or a separate result names its call id.
#[derive(Debug, Clone, Default, PartialEq, Hash, Serialize, Deserialize)]
pub struct WebSearch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<SearchAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<ToolStatus>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SearchSource>,
    /// Detailed results can cover a different set of URLs than the action's source list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub results: Vec<SearchSource>,
}

#[derive(Debug, Clone, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchAction {
    Search {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        query: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        queries: Vec<String>,
    },
    OpenPage {
        url: String,
    },
    FindInPage {
        url: String,
        pattern: String,
    },
}

/// A result need not be cited. A citation on a text node points to its URL.
#[derive(Debug, Clone, PartialEq, Hash, Serialize, Deserialize)]
pub struct SearchSource {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encrypted: Option<Sealed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native: Option<Native>,
}

/// Names a built-in call, so that filters, logs and billing need no native names.
#[derive(Debug, Clone, PartialEq, Hash, Serialize, Deserialize)]
pub struct BuiltinCall {
    pub tool: BuiltinTool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search: Option<Box<WebSearch>>,
    pub executor: Executor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
    /// The operation, such as an MCP tool or `spawn_agent`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The MCP server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    /// JSON text. Absent when the native call has no arguments member.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arguments: Option<String>,
    /// The call failed, for a protocol that puts the result in the call.
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_error: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<Caller>,
}

/// The separate result object of a built-in call. Responses puts most results in the call.
#[derive(Debug, Clone, PartialEq, Hash, Serialize, Deserialize)]
pub struct BuiltinResult {
    pub tool: BuiltinTool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SearchSource>,
    pub executor: Executor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_error: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<Caller>,
    /// Definitions exposed by a tool search, available on subsequent turns.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<Tool>,
}

/// New controls from this point of the conversation on. Absent members stay as they were. An
/// encoder for a protocol without such updates applies them to the request itself.
#[derive(Debug, Clone, Default, PartialEq, Hash, Serialize, Deserialize)]
pub struct ConfigUpdate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<ToolChange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<ReasoningConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_format: Option<ResponseFormat>,
    /// The controls hold for the next turn only.
    #[serde(default, skip_serializing_if = "is_false")]
    pub turn_only: bool,
}

impl ConfigUpdate {
    /// A client-side search result enables one named tool at this position.
    pub(crate) fn tool_reference(&self) -> Option<&str> {
        let ToolChange::Edit { add, remove } = self.tools.as_ref()? else {
            return None;
        };
        match add.as_slice() {
            [
                ToolEntry::Enable(ToolRef::Client {
                    name,
                    namespace: None,
                    syntax: ToolSyntax::Function,
                }),
            ] if remove.is_empty()
                && !self.turn_only
                && self.reasoning.is_none()
                && self.response_format.is_none() =>
            {
                Some(name)
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolChange {
    Replace {
        tools: Vec<ToolEntry>,
    },
    /// Changes at once. Changes that depend on each other come in nodes of their own.
    Edit {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        add: Vec<ToolEntry>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        remove: Vec<ToolRef>,
    },
}

#[derive(Debug, Clone, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolEntry {
    Define(Box<Tool>),
    /// A tool that the request already defined but kept from the model.
    Enable(ToolRef),
}

/// A summary that replaces everything before it.
#[derive(Debug, Clone, Default, PartialEq, Hash, Serialize, Deserialize)]
pub struct Compaction {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// The encrypted form of the summary. A signature of the readable one is on the node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sealed: Option<Sealed>,
    /// The tool changes that the summary replaces.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_changes: Vec<ToolChange>,
}

impl Compaction {
    /// A signature or a list of tool changes alone cannot replace the conversation.
    pub(crate) fn has_content(&self) -> bool {
        self.summary.as_ref().is_some_and(|s| !s.trim().is_empty())
            || self
                .sealed
                .as_ref()
                .is_some_and(|s| !s.value.trim().is_empty())
    }
}

/// Only an encoder for `origin` can write this node. Any other encoder returns
/// [`Unsupported`](super::Unsupported), unless the node is a `notice`. A cache marker is taken out
/// of `body` into the node.
#[derive(Debug, Clone, PartialEq, Hash, Serialize, Deserialize)]
pub struct Opaque {
    pub origin: Protocol,
    pub level: OpaqueLevel,
    pub name: String,
    pub body: Value,
    /// The object tells the client something and the model nothing, such as a fallback marker.
    /// Another protocol leaves it out and lists the loss.
    #[serde(default, skip_serializing_if = "is_false")]
    pub notice: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpaqueLevel {
    /// An entry of the conversation, next to messages.
    Item,
    /// A part inside a message or a tool result.
    Part,
}
