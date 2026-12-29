//! The OpenAI Responses protocol.

mod citations;
mod compaction;
mod conversation;
mod echo;
mod encode;
mod error;
mod events;
mod ids;
mod image_tool;
mod items;
mod links;
mod media;
mod parts;
mod repeats;
mod request;
mod response;
mod search;
mod stream_decode;
mod stream_encode;
mod stream_final;
mod stream_items;
mod stream_native;
mod stream_outcome;
mod stream_words;
mod tools;
mod usage;
mod write;

pub(crate) use compaction::{checkpoint, seal_checkpoint};
pub use encode::encode_request;
pub use error::{decode_error, encode_error};
pub(super) use events::is_sound;
pub use items::read_items;
pub(crate) use request::compaction_trigger;
pub use request::decode_request;
pub use response::{decode_response, encode_response};
pub use stream_decode::StreamDecoder;
pub use stream_encode::StreamEncoder;

use super::openai::write_cache_breakpoint;
use super::value::Object;
use crate::urp::{
    BuiltinTool, CacheBreakpoint, Kind, Layout, Node, Opaque, OpaqueLevel, Protocol, Role, Slot,
    Unsupported,
};
use serde_json::{Map, Value};

const ORIGIN: Protocol = Protocol::Responses;

fn unsupported(what: &'static str) -> Unsupported {
    Unsupported {
        target: ORIGIN,
        what,
    }
}

/// The tool behind a native name such as `web_search_preview_2025_03_11`, `code_interpreter_call`
/// or `video_read_call_output`. The native name stays in the layout.
fn builtin_tool(name: &str) -> BuiltinTool {
    // An aggregator puts its own name in front of its tools, as in `openrouter:image_generation`.
    let name = name.split_once(':').map_or(name, |(_, name)| name);
    let name = name.strip_suffix("_output").unwrap_or(name);
    match name.strip_suffix("_call").unwrap_or(name) {
        "code_interpreter" => BuiltinTool::CodeExecution,
        "computer_use_preview" => BuiltinTool::Computer,
        "local_shell" => BuiltinTool::Shell,
        "deepseek_read_url" => BuiltinTool::WebFetch,
        "mcp_list_tools" | "mcp_approval_request" | "mcp_approval_response" => BuiltinTool::Mcp,
        "multi_agent" => BuiltinTool::Agent,
        "programmatic_tool_calling" => BuiltinTool::Program,
        "video_metadata" | "video_read" => BuiltinTool::Video,
        name if name.starts_with("web_search") || name == "deepseek_web_search" => {
            BuiltinTool::WebSearch
        }
        name => BuiltinTool::from(name.to_owned()),
    }
}

/// The name of a tool in a definition or a reference, for one that no layout names.
fn builtin_name(tool: &BuiltinTool) -> &str {
    match tool {
        BuiltinTool::CodeExecution => "code_interpreter",
        BuiltinTool::Program => "programmatic_tool_calling",
        BuiltinTool::Video => "video_read",
        tool => tool.as_str(),
    }
}

/// An id for an object that the provider gave none.
fn new_id(prefix: &str) -> String {
    format!("{prefix}_{}", uuid::Uuid::new_v4().simple())
}

fn typed(kind: &str) -> Object {
    Map::from_iter([("type".to_owned(), Value::from(kind))])
}

fn type_of(object: &Object) -> &str {
    object.get("type").and_then(Value::as_str).unwrap_or("")
}

fn is_list(value: Option<&Value>) -> bool {
    value
        .and_then(Value::as_array)
        .is_some_and(|items| !items.is_empty())
}

/// Keeps an object that URP has no kind for. A marker that the node can hold completely moves out
/// of the body, so that rules on markers see it.
fn opaque(role: Role, level: OpaqueLevel, name: &str, mut body: Value) -> Node {
    let cache = take_marker(&mut body);
    let mut node = Node::new(
        role,
        Kind::Opaque(Opaque {
            origin: ORIGIN,
            level,
            name: name.to_owned(),
            body,
            notice: false,
        }),
    );
    node.cache = cache;
    node
}

fn take_marker(body: &mut Value) -> Option<CacheBreakpoint> {
    const MARKER: &str = "prompt_cache_breakpoint";
    let object = body.as_object_mut()?;
    let marker = object.get(MARKER)?.as_object()?;
    let whole = marker.get("mode")? == "explicit"
        && marker
            .iter()
            .all(|(key, value)| key == "mode" || (key == "ttl" && value.is_string()));
    if !whole {
        return None;
    }
    let ttl = marker.get("ttl").and_then(Value::as_str).map(str::to_owned);
    object.shift_remove(MARKER);
    Some(CacheBreakpoint {
        ttl,
        managed: false,
    })
}

fn write_opaque(opaque: Opaque, cache: Option<&CacheBreakpoint>) -> Value {
    let mut body = opaque.body;
    if let (Value::Object(object), Some(cache)) = (&mut body, cache) {
        write_cache_breakpoint(cache, object);
    }
    body
}

/// The layout of an object in the list `key`, such as an allowed tool.
fn entry_layout<'a>(layout: Option<&'a Layout>, key: &str, index: usize) -> Option<&'a Layout> {
    match layout?.get(key)? {
        Slot::List(slots) => match slots.get(index)? {
            Slot::Object(entry) => Some(entry),
            _ => None,
        },
        _ => None,
    }
}
