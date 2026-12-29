//! The Anthropic Messages protocol.

mod blocks;
mod citations;
mod context;
mod conversation;
mod encode;
mod error;
mod image;
mod media;
mod reply;
mod request;
mod response;
mod search;
mod stream_decode;
mod stream_encode;
mod tools;
mod track;
mod usage;
mod write;

pub use encode::encode_request;
pub use error::{decode_error, encode_error};
pub use reply::encode_response;
pub use request::decode_request;
pub use response::decode_response;
pub use stream_decode::StreamDecoder;
pub use stream_encode::StreamEncoder;

use crate::urp::{BuiltinTool, Protocol};

const ORIGIN: Protocol = Protocol::Messages;

/// A Messages client needs an HTTP error rather than an error inside a successful response.
pub(crate) fn response_error(response: &crate::urp::Response) -> Option<crate::urp::ApiError> {
    use crate::urp::Kind;
    if let Some(error) = reply::failure(&response.end) {
        return Some(error);
    }
    let empty = response.output.iter().all(|node| match &node.kind {
        Kind::Empty => true,
        Kind::Text(text) => text.text.is_empty(),
        _ => false,
    });
    if empty {
        reply::missing_answer(&response.end)
    } else {
        None
    }
}

pub(super) fn checkpoint(node: crate::urp::Node) -> Option<serde_json::Value> {
    write::block(
        node,
        write::Side::Provider,
        &mut crate::urp::Losses::default(),
    )
    .ok()?
}

pub(super) fn read_checkpoint(value: serde_json::Value) -> crate::urp::Node {
    blocks::block(value, &crate::urp::Role::Assistant)
}

/// The tool behind a native name such as `web_search_20260318`, `computer_toolset_20260801` or
/// `bash_code_execution_tool_result`. The native name stays in the layout.
fn builtin_tool(name: &str) -> BuiltinTool {
    let name = name.strip_suffix("_tool_result").unwrap_or(name);
    let name = match name.rsplit_once('_') {
        Some((head, version))
            if version.len() == 8 && version.bytes().all(|b| b.is_ascii_digit()) =>
        {
            head
        }
        _ => name,
    };
    match name {
        "bash" => BuiltinTool::Shell,
        "bash_code_execution" | "text_editor_code_execution" => BuiltinTool::CodeExecution,
        "computer_toolset" => BuiltinTool::Computer,
        "browser_toolset" => BuiltinTool::Browser,
        "mcp_toolset" => BuiltinTool::Mcp,
        "advisor" => BuiltinTool::Agent,
        "wait" => BuiltinTool::Clock,
        "tool_search_tool" | "tool_search_tool_regex" | "tool_search_tool_bm25" => {
            BuiltinTool::ToolSearch
        }
        name if name.starts_with("str_replace") => BuiltinTool::TextEditor,
        name => BuiltinTool::from(name.to_owned()),
    }
}
