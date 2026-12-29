//! A generation request. Runtime state of the gateway is not part of it.

use super::{
    CacheBreakpoint, Kind, Media, Native, Node, Protocol, Service, ToolSyntax, Transcript,
};
use crate::urp::ImageGenerationOptions;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Number, Value};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<Fallback>,
    pub input: Transcript,
    #[serde(default, skip_serializing_if = "ServerHistory::is_empty")]
    pub history: ServerHistory,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<bool>,
    /// Whether a stream reports usage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream_usage: Option<bool>,
    /// How many answers the client wants. A protocol without this returns
    /// [`Unsupported`](super::Unsupported) for more than one. A response holds the first answer,
    /// and the layout keeps the others, so only a client of the same protocol can get them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidates: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_p: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_k: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presence_penalty: Option<Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frequency_penalty: Option<Number>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stop: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logprobs: Option<LogprobConfig>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<ReasoningConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verbosity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_format: Option<ResponseFormat>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub output_modalities: Vec<Modality>,
    /// Options of an image request. An image tool keeps its own in [`ToolSpec::Builtin`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_generation: Option<ImageGenerationOptions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<AudioOutput>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<Tool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<ToolChoice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parallel_tool_calls: Option<bool>,

    #[serde(default, skip_serializing_if = "PromptCache::is_empty")]
    pub cache: PromptCache,
    #[serde(default, skip_serializing_if = "Service::is_empty")]
    pub service: Service,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compaction: Option<Compact>,
    /// History edits expressed in turns or calls, independent of the provider's tokenizer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub context_edits: Vec<ContextEdit>,
    /// The client collects the response later instead of waiting for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<bool>,
    /// Chat and Responses share this object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moderation: Option<Value>,
    /// Names the session of the client, which routing keeps on one channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// The end user, which Messages puts in `metadata.user_id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub safety_identifier: Option<String>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub metadata: Map<String, Value>,

    /// Members that an operator adds to the upstream body. No decoder writes here.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub extra: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native: Option<Native>,
}

/// Content to clear from the prompt, not the client's copy of the conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextEdit {
    ClearThinking {
        keep: Option<ThinkingHistory>,
    },
    ClearTools {
        after_calls: u64,
        keep: Option<u64>,
        clear_inputs: Option<bool>,
        exclude: Option<Vec<String>>,
    },
}

/// Turns include the assistant turn in progress, even before its first thought.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThinkingHistory {
    All,
    Turns(u64),
}

impl Request {
    /// Only a callable client function can discover tools in a later result. A hosted
    /// search belongs to the upstream instead and can disappear during translation.
    pub(crate) fn client_discovery(&self) -> bool {
        let mut callable = false;
        for tool in &self.tools {
            match &tool.spec {
                ToolSpec::Builtin {
                    tool: super::BuiltinTool::ToolSearch,
                    ..
                } => return false,
                ToolSpec::Function { .. } if tool.deferred != Some(true) => callable = true,
                _ => {}
            }
        }
        callable || self.input.iter().any(|node| {
            matches!(&node.kind, Kind::ToolResult(result) if result.output.iter().any(|part| {
                matches!(&part.kind, Kind::ConfigUpdate(update) if update.tool_reference().is_some())
            }))
        })
    }

    /// Messages can put a session identifier inside metadata.user_id alongside fields that
    /// change when the user resumes from a different entry point. Borrow it without changing
    /// the original identifier, which a native upstream still needs verbatim.
    pub(crate) fn session_id(&self) -> Option<&str> {
        if let Some(session) = &self.session {
            return Some(session);
        }
        if self.native.as_ref()?.origin() != Protocol::Messages {
            return None;
        }
        #[derive(Deserialize)]
        struct Identity<'a> {
            session_id: &'a str,
        }
        let user = self.user.as_deref()?.trim_start();
        if !user.starts_with('{') {
            return None;
        }
        let id = serde_json::from_str::<Identity<'_>>(user).ok()?.session_id;
        (!id.is_empty()).then_some(id)
    }

    /// Visits every cache marker, in the order of the prompt.
    pub fn each_marker(&mut self, visit: &mut impl FnMut(&mut Option<CacheBreakpoint>)) {
        fn is_marked(node: &Node) -> bool {
            let inner = match &node.kind {
                Kind::ToolResult(result) => result.output.as_slice(),
                _ => &[],
            };
            node.cache.is_some() || inner.iter().any(is_marked)
        }
        fn in_node(node: &mut Node, visit: &mut impl FnMut(&mut Option<CacheBreakpoint>)) {
            if let Kind::ToolResult(result) = &mut node.kind {
                for part in &mut result.output {
                    in_node(part, visit);
                }
            }
            if node.cache.is_some() {
                visit(&mut node.cache);
            }
        }
        for tool in self.tools.iter_mut().filter(|tool| tool.cache.is_some()) {
            visit(&mut tool.cache);
        }
        for node in self.input.nodes.iter_mut().filter(|node| is_marked(node)) {
            in_node(node, visit);
        }
        let messages = self.input.messages.iter_mut();
        for message in messages.filter(|message| message.cache.is_some()) {
            visit(&mut message.cache);
        }
    }
}

/// Models that the provider may answer with instead of [`Request::model`]. Such an answer can cost
/// more, and the client may have no right to the model. The gateway therefore removes this field
/// unless the channel allows it, and an encoder writes whatever is left.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fallback {
    /// The provider picks the models.
    Provider,
    Models(Vec<FallbackModel>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FallbackModel {
    pub model: String,
    /// Holds the controls that a Messages entry sets for this model alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native: Option<Native>,
}

/// The part of the conversation that the provider holds. Every member but `store` stands for
/// content, which an encoder for another protocol cannot leave out, see
/// [`ServerHistory::reference`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ServerHistory {
    /// The response, message or interaction that this request continues.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<String>,
    /// The Gemini `cachedContent` in front of the input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_content: Option<String>,
    /// A stored prompt with its variables, as Responses has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<Value>,
    /// The [`End::continuation`](super::End::continuation) of the response to resume.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation: Option<String>,
    /// Whether the provider keeps this turn, so that a later request can continue it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub store: Option<bool>,
}

impl ServerHistory {
    fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The name of a member that stands for content, for [`Unsupported`](super::Unsupported).
    pub fn reference(&self) -> Option<&'static str> {
        let Self {
            previous_id,
            conversation,
            cached_content,
            prompt,
            continuation,
            store: _,
        } = self;
        [
            (previous_id.is_some(), "a previous response"),
            (conversation.is_some(), "a stored conversation"),
            (cached_content.is_some(), "cached content"),
            (prompt.is_some(), "a stored prompt"),
            (continuation.is_some(), "a continuation"),
        ]
        .into_iter()
        .find_map(|(present, name)| present.then_some(name))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PromptCache {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<CachePlacement>,
    /// Lifetime of an entry whose breakpoint names none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retention: Option<String>,
    /// Like [`CacheBreakpoint::managed`], for the placement.
    #[serde(skip)]
    pub managed: bool,
}

impl PromptCache {
    fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

open_enum! {
    /// Who places the cache breakpoints.
    CachePlacement {
        /// The provider, as the top-level `cache_control` of Messages asks for.
        Implicit = "implicit",
        /// The client, by marking nodes.
        Explicit = "explicit",
    }
}

/// When the provider summarizes the conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Compact {
    /// Return a replacement input window, which can include retained items alongside the summary.
    Window,
    /// Once the conversation reaches a size. Absent means the provider default.
    At {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_tokens: Option<u64>,
    },
    /// Now, and nothing else. An encoder without such a request returns
    /// [`Unsupported`](super::Unsupported), because the client would get an answer instead.
    Now {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        instructions: Option<String>,
    },
}

open_enum! {
    Modality {
        Text = "text",
        Image = "image",
        Audio = "audio",
        Video = "video",
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioOutput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogprobConfig {
    /// Absent when the client only sent `top`, which some providers reject.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top: Option<u32>,
}

/// A client may contradict itself here, so read the switch through
/// [`ReasoningConfig::is_disabled`].
#[derive(Debug, Clone, Default, PartialEq, Hash, Serialize, Deserialize)]
pub struct ReasoningConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<Effort>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<ReasoningMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_tokens: Option<u64>,
    /// Which summary to write.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// How the provider shows thinking text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
    /// Whether the client asked to receive reasoning at all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub returned: Option<bool>,
    /// Whether the client asked for the encrypted state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encrypted: Option<bool>,
    /// Which earlier reasoning the model may see, such as `current_turn`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persistent: Option<PersistentReasoning>,
}

impl ReasoningConfig {
    pub fn is_disabled(&self) -> bool {
        match &self.mode {
            Some(mode) => *mode == ReasoningMode::Disabled,
            None => self.effort == Some(Effort::None) || self.budget_tokens == Some(0),
        }
    }
}

/// Reasoning that goes on after a response ends. Neither contract translates into the other.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PersistentReasoning {
    /// The provider keeps the clock.
    Hosted { deadline: String },
    /// The client keeps the clock, as Codex does.
    Client,
}

open_enum! {
    Effort {
        None = "none",
        Minimal = "minimal",
        Low = "low",
        Medium = "medium",
        High = "high",
        XHigh = "xhigh",
        Max = "max",
    }
}

open_enum! {
    ReasoningMode {
        Enabled = "enabled",
        Disabled = "disabled",
        Adaptive = "adaptive",
        BetweenTools = "between_tools",
        /// The normal variant of a Responses model.
        Standard = "standard",
        /// The more expensive one.
        Pro = "pro",
    }
}

#[derive(Debug, Clone, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResponseFormat {
    Text,
    JsonObject,
    JsonSchema {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        schema: Schema,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        strict: Option<bool>,
    },
}

/// A schema as the client wrote it. An encoder for another protocol translates the dialect.
#[derive(Debug, Clone, PartialEq, Hash, Serialize, Deserialize)]
pub struct Schema {
    #[serde(default)]
    pub dialect: SchemaDialect,
    pub value: Value,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SchemaDialect {
    #[default]
    JsonSchema,
    /// The OpenAPI subset of Gemini, with types such as `OBJECT`.
    OpenApi,
}

#[derive(Debug, Clone, PartialEq, Hash, Serialize, Deserialize)]
pub struct Tool {
    /// Absent only for a tool that the provider names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub spec: ToolSpec,
    /// What may call the tool. Empty means the provider default.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub callers: Vec<ToolCaller>,
    /// Defined, but kept from the model until a tool search or a config update enables it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deferred: Option<bool>,
    /// The model may go on without waiting for the result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detached: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache: Option<CacheBreakpoint>,
    /// Position of the native entry that declared several tools at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native: Option<Native>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolCaller {
    Model,
    Program,
}

#[derive(Debug, Clone, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolSpec {
    /// Any tool with a schema, also when Messages calls it `custom`.
    Function {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parameters: Option<Schema>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_schema: Option<Schema>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        strict: Option<bool>,
    },
    Custom {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        format: Option<CustomFormat>,
    },
    /// The only way to put a tool in a namespace.
    Namespace { tools: Vec<Tool> },
    /// Any other configuration stays in the layout of the tool.
    Builtin {
        tool: super::BuiltinTool,
        origin: Protocol,
        /// The MCP server.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        server: Option<String>,
        /// The model that runs the tool, such as an image model.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        search: Option<Box<SearchOptions>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        image: Option<Box<ImageGenerationOptions>>,
        /// Marks the area that an image tool may change.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mask: Option<Box<Media>>,
        /// A client-side discovery call is distinct from a provider searching its own tools.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client_search: Option<Box<ClientSearch>>,
    },
}

#[derive(Debug, Clone, PartialEq, Hash, Serialize, Deserialize)]
pub struct ClientSearch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameters: Option<Schema>,
}

/// Where a search tool looks, and how much it brings back.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SearchOptions {
    /// The maximum number of searches this tool may run in a turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_uses: Option<u64>,
    /// False permits only cached results, never a live request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_web_access: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub indexed_web_access: Option<bool>,
    /// How much of the results goes into the context, which decides the price.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_size: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_domains: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_domains: Vec<String>,
    /// Roughly where the user is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<Location>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Location {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub city: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CustomFormat {
    Text,
    Grammar { syntax: String, definition: String },
}

/// Points at a tool of the request.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolRef {
    Client {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        namespace: Option<String>,
        #[serde(default)]
        syntax: ToolSyntax,
    },
    Namespace {
        name: String,
    },
    Builtin {
        tool: super::BuiltinTool,
        /// The MCP server, when the reference names one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        server: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolChoice {
    Auto,
    None,
    /// At least one call.
    Required,
    /// Text or calls, with calls held to their schemas.
    Validated,
    Tool {
        tool: ToolRef,
    },
    Allowed {
        mode: AllowedMode,
        tools: Vec<ToolRef>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AllowedMode {
    Auto,
    Required,
    Validated,
}
