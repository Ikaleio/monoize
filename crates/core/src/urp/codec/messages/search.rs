//! Search inputs are an object in a complete message, but JSON fragments on the wire.

use super::{ORIGIN, track::Track};
use crate::urp::{
    BuiltinCall, BuiltinTool, Citation, CitationSource, Delta, Kind, Losses, Node, Owner, Reader,
    SearchAction, SearchSource, Shape, ToolStatus, ToolUsage, Usage, WebSearch,
    codec::{
        search::{query, split_query, write_sources},
        value::string,
    },
};
use serde_json::{Value, json};

pub(super) fn read_input(reader: &mut Reader) -> Option<Box<WebSearch>> {
    if !reader.peek("input")?.get("query")?.is_string() {
        return None;
    }
    reader.object("input", |input| {
        query(
            input.take("query", string).unwrap_or_default(),
            ToolStatus::Running,
        )
    })
}

pub(super) fn complete(node: &Node) -> Option<Node> {
    let Kind::BuiltinCall(call) = &node.kind else {
        return None;
    };
    if call.tool != BuiltinTool::WebSearch {
        return None;
    }
    let (words, rest) = split_query(call.arguments.as_deref()?)?;
    let mut node = node.clone();
    let Kind::BuiltinCall(call) = &mut node.kind else {
        return None;
    };
    call.arguments = rest;
    call.search = Some(query(words, ToolStatus::Running));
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

/// A Responses search often lists just URLs. Titles and sometimes even the URLs themselves
/// arrive on the next text part. Messages clients consume the links from the result block.
fn enrich<'a>(search: &mut WebSearch, citations: impl Iterator<Item = &'a Citation>) {
    let only_citations = search.sources.is_empty() && search.results.is_empty();
    for citation in citations {
        let CitationSource::Url { url, title } = &citation.source else {
            continue;
        };
        if let Some(source) = search
            .sources
            .iter_mut()
            .chain(&mut search.results)
            .find(|source| source.url == *url)
        {
            if source.title.is_none() {
                source.title.clone_from(title);
            }
        } else if only_citations {
            search.sources.push(SearchSource {
                url: url.clone(),
                title: title.clone(),
                encrypted: None,
                native: None,
            });
        }
    }
}

pub(super) fn fill_titles(nodes: &mut [Node]) {
    let mut following = None;
    for node in nodes.iter_mut().rev() {
        match &mut node.kind {
            Kind::Text(text) => following = Some(&text.citations),
            Kind::BuiltinCall(call) => {
                if let (Some(search), Some(citations)) = (&mut call.search, following) {
                    enrich(search, citations.iter());
                }
            }
            _ => following = None,
        }
    }
}

/// Wait at most for the adjacent text, only for an incomplete result list. Everything else
/// continues streaming immediately, including searches that already have titles.
pub(super) fn awaiting_titles(call: &mut Track, rest: &[Track]) -> bool {
    let Some(node) = call.head.as_mut() else {
        return false;
    };
    let Kind::BuiltinCall(call) = &mut node.kind else {
        return false;
    };
    let Some(search) = &mut call.search else {
        return false;
    };
    let complete =
        !search.sources.is_empty() && search.sources.iter().all(|source| source.title.is_some());
    if complete || !search.results.is_empty() || search.status != Some(ToolStatus::Completed) {
        return false;
    }
    let Some(next) = rest.iter().find(|track| track.shape != Shape::BuiltinCall) else {
        return true;
    };
    if next.shape != Shape::Text {
        return false;
    }
    if !next.done {
        return true;
    }
    let citations = next
        .pending
        .iter()
        .filter_map(|delta| match delta {
            Delta::Text { citations, .. } => Some(citations),
            _ => None,
        })
        .flatten();
    enrich(search, citations);
    false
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
    // Empty or failed results carry no encrypted documents to distinguish them on replay.
    let id = format!("srvtoolu_ws_{}", id.strip_prefix("ws_").unwrap_or(&id));
    let content = match search.status {
        Some(ToolStatus::Failed | ToolStatus::Incomplete | ToolStatus::Running) => {
            json!({"type":"web_search_tool_result_error", "error_code":"unavailable"})
        }
        _ => Value::Array(write_sources(
            crate::urp::codec::search::results(&mut search),
            ORIGIN,
        )),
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
            let synthetic = result.sources.is_empty()
                && result
                    .call_id
                    .as_deref()
                    .is_some_and(|id| id.starts_with("srvtoolu_ws_"));
            if result.tool == BuiltinTool::WebSearch
                && (synthetic
                    || result.sources.iter().any(|source| {
                        source
                            .encrypted
                            .as_ref()
                            .is_none_or(|sealed| sealed.origin != ORIGIN)
                    }))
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
