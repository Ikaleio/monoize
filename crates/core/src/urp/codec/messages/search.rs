//! Search inputs are an object in a complete message, but JSON fragments on the wire.

use super::{ORIGIN, builtin_tool};
use crate::urp::{
    BuiltinCall, CitationSource, Losses, Owner, ToolUsage, Usage, codec::search::write_sources,
};
use crate::urp::{
    BuiltinTool, Kind, Node, Reader, SearchAction, ToolStatus, WebSearch, codec::value::string,
};
use serde_json::{Value, json};

fn action(query: String) -> Box<WebSearch> {
    Box::new(WebSearch {
        action: Some(SearchAction::Search {
            query: Some(query),
            queries: Vec::new(),
        }),
        status: Some(ToolStatus::Running),
        sources: Vec::new(),
    })
}

pub(super) fn read_input(reader: &mut Reader) -> Option<Box<WebSearch>> {
    if builtin_tool(reader.peek("name")?.as_str()?) != BuiltinTool::WebSearch
        || !reader.peek("input")?.get("query")?.is_string()
    {
        return None;
    }
    reader.object("input", |input| {
        action(input.take("query", string).unwrap_or_default())
    })
}

pub(super) fn complete(node: &Node) -> Option<Node> {
    let Kind::BuiltinCall(call) = &node.kind else {
        return None;
    };
    if call.tool != BuiltinTool::WebSearch {
        return None;
    }
    let mut input: serde_json::Map<String, Value> =
        serde_json::from_str(call.arguments.as_deref()?).ok()?;
    let query = string(input.shift_remove("query")?).ok()?;
    let mut node = node.clone();
    let Kind::BuiltinCall(call) = &mut node.kind else {
        return None;
    };
    call.arguments = (!input.is_empty()).then(|| Value::Object(input).to_string());
    call.search = Some(action(query));
    Some(node)
}

pub(super) fn input(search: WebSearch) -> Option<Value> {
    match search.action? {
        SearchAction::Search { query, queries } => {
            let query = query.or_else(|| queries.into_iter().next())?;
            Some(json!({"query":query}))
        }
        SearchAction::OpenPage { url } => Some(json!({"query":url})),
        SearchAction::FindInPage { url, pattern } => {
            Some(json!({"query":format!("{pattern} {url}")}))
        }
    }
}

pub(super) fn failed(content: Option<&Value>) -> bool {
    let error = |value: &Value| {
        value
            .get("type")
            .is_some_and(|kind| kind == "web_search_tool_result_error")
    };
    content.is_some_and(|value| {
        error(value)
            || value
                .as_array()
                .is_some_and(|items| items.iter().any(error))
    })
}

pub(super) fn translated(node: &Node) -> bool {
    matches!(&node.kind, Kind::BuiltinCall(call) if call.tool == BuiltinTool::WebSearch && call.search.is_some())
        && node.layout(ORIGIN).is_none()
}

/// Client-facing blocks only. No other provider can issue an encrypted search document.
pub(super) fn blocks(node: Node) -> Option<[Value; 2]> {
    let Kind::BuiltinCall(BuiltinCall {
        search: Some(mut search),
        call_id,
        ..
    }) = node.kind
    else {
        return None;
    };
    let id = node
        .id
        .or(call_id)
        .unwrap_or_else(|| uuid::Uuid::new_v4().simple().to_string());
    let id = format!("srvtoolu_{id}");
    let content = match search.status {
        Some(ToolStatus::Failed | ToolStatus::Incomplete | ToolStatus::Running) => {
            json!({"type":"web_search_tool_result_error", "error_code":"unavailable"})
        }
        _ => Value::Array(write_sources(std::mem::take(&mut search.sources), ORIGIN)),
    };
    let input = input(*search)?;
    Some([
        json!({"type":"server_tool_use", "name":"web_search", "id":id, "input":input}),
        json!({"type":"web_search_tool_result", "tool_use_id":id, "content":content}),
    ])
}

/// The signed form can be replayed verbatim. For a display-only result remove both halves;
/// otherwise the provider would see a dangling server call or an unsigned document.
pub(super) fn retain_signed(nodes: &mut Vec<Node>, losses: &mut Losses) {
    let unsigned: Vec<_> = nodes
        .iter()
        .filter_map(|node| {
            let Kind::BuiltinResult(result) = &node.kind else {
                return None;
            };
            if result.tool == BuiltinTool::WebSearch
                && result.sources.iter().any(|source| {
                    source
                        .encrypted
                        .as_ref()
                        .is_none_or(|sealed| sealed.origin != ORIGIN)
                })
            {
                result.call_id.clone()
            } else {
                None
            }
        })
        .collect();
    if !unsigned.is_empty() {
        nodes.retain(|node| {
            let id = match &node.kind {
                Kind::BuiltinCall(call) if call.tool == BuiltinTool::WebSearch => &call.call_id,
                Kind::BuiltinResult(result) if result.tool == BuiltinTool::WebSearch => {
                    &result.call_id
                }
                _ => return true,
            };
            id.as_ref().is_none_or(|id| !unsigned.contains(id))
        });
        losses.add(Owner::Node, None, "web_search.unsigned_results");
    }
}

pub(super) fn signed(citation: &crate::urp::Citation) -> bool {
    !matches!(citation.source, CitationSource::Url { .. })
        || citation
            .native
            .as_ref()
            .and_then(|native| native.layout(ORIGIN))
            .is_some_and(|layout| layout.get("encrypted_index").is_some())
}

/// The client displays a count even for providers which only listed the calls themselves.
pub(super) fn count(searches: u64, usage: &mut Option<Usage>) {
    if searches == 0 {
        return;
    }
    let tools = &mut usage.get_or_insert_default().tools;
    if !tools
        .iter()
        .any(|usage| usage.tool == BuiltinTool::WebSearch)
    {
        tools.push(ToolUsage {
            tool: BuiltinTool::WebSearch,
            calls: Some(searches),
            sessions: None,
            minutes: None,
            tokens: None,
        });
    }
}
