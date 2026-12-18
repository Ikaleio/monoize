use super::*;

mod namespace;
mod promotion;

use namespace::bridge_namespace_selector;
use promotion::active_tool_transports;

pub(in crate::handlers) use namespace::{
    restore_messages_custom_tool_calls, restore_tool_namespace_event, restore_tool_namespace_node,
    tool_namespace_aliases,
};
pub(super) use promotion::messages_custom_bridge_names;
pub(in crate::handlers) use promotion::promote_responses_additional_tools;

pub(in crate::handlers) fn server_tool_usage_classes_for_request(
    req: &urp::UrpRequest,
) -> Vec<String> {
    let mut out = Vec::new();
    for tool in req.tools.as_deref().unwrap_or_default() {
        let Some(class) = server_tool_usage_class(tool) else {
            continue;
        };
        if !out.iter().any(|existing| existing == class) {
            out.push(class.to_string());
        }
    }
    if req
        .extra_body
        .get("web_search_options")
        .is_some_and(|value| !value.is_null() && *value != Value::Bool(false))
        && !out.iter().any(|existing| existing == "web_search")
    {
        out.push("web_search".to_string());
    }
    out
}

/// Strips protocol date-version suffixes (`_YYYYMMDD` for Messages,
/// `_YYYY_MM_DD` for Responses) from a native server tool type.
fn strip_server_tool_version_suffix(tool_type: &str) -> &str {
    let bytes = tool_type.as_bytes();
    if bytes.len() > 11
        && bytes[bytes.len() - 11] == b'_'
        && bytes[bytes.len() - 6] == b'_'
        && bytes[bytes.len() - 3] == b'_'
        && bytes[bytes.len() - 10..bytes.len() - 6]
            .iter()
            .all(u8::is_ascii_digit)
        && bytes[bytes.len() - 5..bytes.len() - 3]
            .iter()
            .all(u8::is_ascii_digit)
        && bytes[bytes.len() - 2..].iter().all(u8::is_ascii_digit)
    {
        return &tool_type[..bytes.len() - 11];
    }
    if let Some((base, suffix)) = tool_type.rsplit_once('_')
        && !base.is_empty()
        && suffix.len() == 8
        && suffix.bytes().all(|byte| byte.is_ascii_digit())
    {
        return base;
    }
    tool_type
}

fn server_tool_usage_class(tool: &urp::ToolDefinition) -> Option<&'static str> {
    if tool.function.is_some() || tool.custom.is_some() {
        return None;
    }
    let normalized = strip_server_tool_version_suffix(tool.tool_type.as_str());
    match normalized {
        "web_search"
        | "web_search_preview"
        | "web_fetch"
        | "openrouter:web_search"
        | "googleSearch"
        | "google_search"
        | "googleSearchRetrieval"
        | "google_search_retrieval"
        | "urlContext"
        | "url_context" => Some("web_search"),
        "file_search" | "fileSearch" | "collections_search" | "attachment_search" => {
            Some("file_search_tool_call")
        }
        "x_search" => Some("x_search"),
        "code_interpreter" => Some("code_interpreter_duration"),
        "code_execution" | "codeExecution" => Some("code_execution_duration"),
        _ => None,
    }
}

#[cfg(test)]
use promotion::tool_wire_name;
#[cfg(test)]
#[path = "../tool_namespace_tests.rs"]
mod tool_namespace_tests;
