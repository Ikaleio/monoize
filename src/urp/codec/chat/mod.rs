//! The OpenAI Chat Completions protocol and its vendor dialects.
//!
//! Vendors add members instead of a version, so a decoder reads every known spelling, and an
//! encoder repeats the one that the client used as long as the upstream knows it.

mod calls;
mod citations;
mod content;
mod controls;
mod conversation;
mod encode;
mod errors;
mod message;
mod parts;
mod paths;
mod reasoning;
mod request;
mod response;
mod stream_calls;
mod stream_chunk;
mod stream_decode;
mod stream_encode;
mod stream_nodes;
mod thoughts;
mod tools;
mod usage;
mod write;

pub use encode::encode_request;
pub use errors::{decode_error, encode_error};
pub use paths::NamedPaths;
pub use request::decode_request;
pub use response::{decode_response, encode_response};
pub(super) use response::{has_other_answer, is_ending};
pub use stream_decode::StreamDecoder;
pub use stream_encode::StreamEncoder;

use super::openai::{cache_breakpoint, write_cache_breakpoint};
use super::value::{Object, Put, sealed};
use super::{Client, ReasoningCopy, Upstream, cache_control, write_cache_control};
use crate::urp::{
    BuiltinTool, CacheBreakpoint, ChatDialect, Layout, Protocol, Reader, Sealed, Unsupported,
    capabilities::{ChatWirePath, ResolvedModelCapabilities},
};
use serde_json::{Value, json};

const ORIGIN: Protocol = Protocol::ChatCompletion;

fn unsupported(what: &'static str) -> Unsupported {
    Unsupported {
        target: ORIGIN,
        what,
    }
}

/// The tool behind a vendor name such as `openrouter:web_search` or `vercel:exa_search`. The vendor
/// name stays in the layout.
fn builtin_tool(name: &str) -> BuiltinTool {
    let name = name.rsplit_once(':').map_or(name, |(_, name)| name);
    match name {
        "x_search" | "file_search" | "tool_search" => BuiltinTool::from(name.to_owned()),
        "bash" => BuiltinTool::Shell,
        "code_interpreter" => BuiltinTool::CodeExecution,
        "datetime" => BuiltinTool::Clock,
        "advisor" | "subagent" => BuiltinTool::Agent,
        "connector" => BuiltinTool::Mcp,
        "document_library" => BuiltinTool::Retrieval,
        "deepseek_read_url" | "tako_contents" => BuiltinTool::WebFetch,
        name if name.ends_with("_search") => BuiltinTool::WebSearch,
        name if name.ends_with("_fetch") => BuiltinTool::WebFetch,
        name => BuiltinTool::from(name.to_owned()),
    }
}

/// Whether the vendor knows the members that OpenRouter added and others copied.
fn is_aggregator(dialect: ChatDialect) -> bool {
    !matches!(dialect, ChatDialect::OpenAi | ChatDialect::DeepSeek)
}

/// What the reader of a message understands.
#[derive(Debug, Clone, Copy)]
struct Form<'a> {
    dialect: ChatDialect,
    /// Absent when a client reads the message.
    capabilities: Option<&'a ResolvedModelCapabilities>,
    model: &'a str,
    /// See [`Client::issuer`].
    issuer: Option<&'a str>,
    /// The member for the words of a thought. Absent when the reader takes none.
    words: Option<&'static str>,
    /// Whether the reader knows `reasoning_details`.
    details: bool,
    /// Whether `reasoning_content` repeats the words.
    copy: ReasoningCopy,
    /// The reader asked for an answer without reasoning.
    hides: bool,
}

impl<'a> Form<'a> {
    fn upstream(upstream: &Upstream<'a>, model: &'a str) -> Self {
        let details = upstream.capabilities.chat_reasoning_details;
        Self {
            dialect: upstream.dialect,
            capabilities: Some(upstream.capabilities),
            model,
            issuer: Some(model),
            words: match upstream.dialect {
                _ if details => Some("reasoning"),
                ChatDialect::DeepSeek => Some("reasoning_content"),
                _ => None,
            },
            details,
            copy: ReasoningCopy::No,
            hides: false,
        }
    }

    /// A client that switches thinking the way DeepSeek does also reads it there.
    fn client(client: &Client<'a>) -> Self {
        let native = client.request.native.as_ref();
        let layout = native.and_then(|native| native.layout(ORIGIN));
        let plain = layout.is_some_and(|layout| layout.is_typed("thinking"));
        Self {
            dialect: ChatDialect::Generic,
            capabilities: None,
            model: client.model,
            issuer: client.issuer(client.model),
            words: Some(if plain {
                "reasoning_content"
            } else {
                "reasoning"
            }),
            details: !plain,
            copy: client.reasoning_content,
            hides: client
                .request
                .reasoning
                .as_ref()
                .is_some_and(|config| config.returned == Some(false)),
        }
    }

    fn is_client(&self) -> bool {
        self.capabilities.is_none()
    }

    /// Whether the reader wants the words of a thought in `reasoning_content` too.
    fn copies(&self, summarized: bool) -> bool {
        match self.copy {
            ReasoningCopy::No => false,
            ReasoningCopy::Always => true,
            ReasoningCopy::WithSummary => summarized,
        }
    }

    /// Where the operator wants the signature of a call.
    fn signature_path(&self) -> Option<&'a ChatWirePath> {
        self.capabilities?.chat_tool_call_signature_path.as_ref()
    }

    /// Writes a cache marker the way the native object had it, unless the upstream only knows
    /// another one. Returns whether it has a place.
    fn put_marker(&self, cache: &CacheBreakpoint, layout: &Layout, object: &mut Object) -> bool {
        let explicit = self
            .capabilities
            .is_some_and(|caps| caps.supports_explicit_cache_breakpoints);
        let native = |key: &str| layout.is_typed(key);
        let accepted = |ttls: &[&str]| CacheBreakpoint {
            ttl: cache.ttl.clone().filter(|ttl| ttls.contains(&ttl.as_str())),
            managed: false,
        };
        match self.dialect {
            ChatDialect::DeepSeek => return false,
            _ if native(BREAKPOINT) => write_cache_breakpoint(cache, object),
            ChatDialect::OpenAi if explicit => {
                write_cache_breakpoint(&accepted(&["30m"]), object);
            }
            ChatDialect::OpenAi => return false,
            _ if native(CACHE_CONTROL) => object.put(CACHE_CONTROL, write_cache_control(cache)),
            _ if explicit => {
                object.put(CACHE_CONTROL, write_cache_control(&accepted(&["5m", "1h"])));
            }
            _ => return false,
        }
        true
    }
}

const BREAKPOINT: &str = "prompt_cache_breakpoint";
const CACHE_CONTROL: &str = "cache_control";

/// Reads a marker in either form. A second one stays in the layout.
fn marker(reader: &mut Reader) -> Option<CacheBreakpoint> {
    cache_control(reader).or_else(|| cache_breakpoint(reader))
}

const EXTRA: &str = "extra_content";

/// Reads the signature that Google adds to a call, an image or a message.
fn google_signature(reader: &mut Reader) -> Option<Sealed> {
    reader
        .peek(EXTRA)?
        .pointer("/google/thought_signature")?
        .as_str()
        .filter(|signature| !signature.is_empty())?;
    reader
        .group(EXTRA, |extra| {
            extra.group("google", |google| {
                google.take("thought_signature", sealed(Protocol::Gemini))
            })
        })
        .flatten()
        .flatten()
}

fn put_signature(signature: &str, object: &mut Object) {
    object.put(EXTRA, json!({"google": {"thought_signature": signature}}));
}

/// Keeps a string in the layout of a stream frame and reads a copy, because the frame repeats what
/// earlier frames said.
fn seen<'a>(reader: &'a Reader, key: &str) -> Option<&'a str> {
    reader
        .peek(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
}
