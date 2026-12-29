//! The Gemini `generateContent` protocol.

mod annotations;
mod contents;
mod decoder;
mod encode;
mod encoder;
mod generation;
mod grounding;
mod image;
mod names;
mod partial_args;
mod parts;
mod request;
mod response;
mod search;
mod tools;
mod usage;
mod write;

pub use decoder::StreamDecoder;
pub use encode::encode_request;
pub use encoder::StreamEncoder;
pub use request::decode_request;
pub use response::{decode_error, decode_response, encode_error, encode_response};
pub(super) use response::{has_other_answer, is_ending};

use crate::urp::{BuiltinTool, Protocol, Unsupported};
use names::snake_case;

const ORIGIN: Protocol = Protocol::Gemini;

fn unsupported(what: &'static str) -> Unsupported {
    Unsupported {
        target: ORIGIN,
        what,
    }
}

/// The tool behind a member of a tool entry, such as `googleSearch`, or behind a tool type of a
/// call, such as `GOOGLE_SEARCH_WEB`. The native name stays in the layout.
fn builtin_tool(name: &str) -> BuiltinTool {
    let name = match name.bytes().any(|letter| letter.is_ascii_lowercase()) {
        true => snake_case(name).into_owned(),
        false => name.to_ascii_lowercase(),
    };
    match name.as_str() {
        "google_search"
        | "google_search_retrieval"
        | "google_search_web"
        | "google_search_image"
        | "enterprise_web_search" => BuiltinTool::WebSearch,
        "url_context" => BuiltinTool::WebFetch,
        "google_maps" => BuiltinTool::Maps,
        "computer_use" => BuiltinTool::Computer,
        "mcp_servers" => BuiltinTool::Mcp,
        "media_processing" => BuiltinTool::Video,
        _ => BuiltinTool::from(name),
    }
}
