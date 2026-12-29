//! Responses keeps the action, status and sources together on a single output item.

use super::stream_encode::StreamEncoder;
use super::{ORIGIN, items::status, typed};
use crate::urp::{
    BuiltinCall, BuiltinResult, BuiltinTool, Kind, Layout, Node, Protocol, Reader, SearchAction,
    Shared, ToolStatus, Unsupported, WebSearch,
    codec::{
        search,
        value::{Object, Put, string, strings, token},
    },
};

/// Returns whether to request the sources. Responses limits all hosted calls together, so a
/// per-search cap can only go on the request when it won't limit unrelated tools.
pub(super) fn controls(
    tools: &[crate::urp::Tool],
    extra: &Object,
    object: &mut Object,
    losses: &mut crate::urp::Losses,
) -> bool {
    use crate::urp::{Owner, ToolSpec};
    let mut sources = false;
    let mut hosted = 0;
    let mut limit = None;
    for tool in tools {
        if let ToolSpec::Builtin {
            search,
            client_search: None,
            ..
        } = &tool.spec
        {
            hosted += 1;
            if crate::urp::compat::is_search(tool) {
                sources = true;
                limit = search
                    .as_ref()
                    .and_then(|options| options.max_uses)
                    .or(limit);
            }
        }
    }
    let Some(limit) = limit else { return sources };
    if hosted == 1 && !extra.contains_key("max_tool_calls") {
        object.put("max_tool_calls", limit);
    } else {
        losses.add(Owner::Tool, None, "search.max_uses");
    }
    sources
}

pub(super) fn read(reader: &mut Reader) -> Box<WebSearch> {
    let mut search = Box::new(WebSearch::default());
    search.results = search::sources(reader, "results", ORIGIN);
    search.status = reader.take_spelled("status", |value| {
        token(value).map(|(name, spelling)| (status(&name), spelling))
    });
    let action = reader.peek("action");
    let name = action.and_then(|action| action.get("type")?.as_str());
    let text = |key: &str| {
        action
            .and_then(|action| action.get(key))
            .is_some_and(|v| v.is_string())
    };
    let readable = match name {
        Some("search") => true,
        Some("open_page") => text("url"),
        Some("find_in_page") => text("url") && text("pattern"),
        _ => false,
    };
    if readable {
        search.action = reader.object("action", |action| {
            let name = action.take("type", string).unwrap_or_default();
            match name.as_str() {
                "open_page" => SearchAction::OpenPage {
                    url: action.take("url", string).unwrap_or_default(),
                },
                "find_in_page" => SearchAction::FindInPage {
                    url: action.take("url", string).unwrap_or_default(),
                    pattern: action.take("pattern", string).unwrap_or_default(),
                },
                _ => {
                    search.sources = search::sources(action, "sources", ORIGIN);
                    SearchAction::Search {
                        query: action.take("query", string),
                        queries: action.take_spelled("queries", strings).unwrap_or_default(),
                    }
                }
            }
        });
    }
    search
}

pub(super) fn write(search: WebSearch, layout: &Layout, object: &mut Object) {
    if let Some(state) = search.status {
        let token = layout.token("status", |name| status(name) == state);
        let default = if state == ToolStatus::Running {
            "in_progress"
        } else {
            state.as_str()
        };
        object.put("status", token.unwrap_or(default));
    }
    if !search.results.is_empty() {
        object.put("results", search::write_sources(search.results, ORIGIN));
    }
    let Some(action) = search.action else { return };
    let action = match action {
        SearchAction::Search { query, queries } => {
            let mut action = typed("search");
            let first = queries.first().filter(|_| layout.is_empty());
            action.put_some("query", query.as_ref().or(first).map(String::as_str));
            if !queries.is_empty() {
                action.put("queries", queries);
            }
            if !search.sources.is_empty() {
                action.put("sources", search::write_sources(search.sources, ORIGIN));
            }
            action
        }
        SearchAction::OpenPage { url } => {
            let mut action = typed("open_page");
            action.put("url", url);
            action
        }
        SearchAction::FindInPage { url, pattern } => {
            let mut action = typed("find_in_page");
            action.put("url", url);
            action.put("pattern", pattern);
            action
        }
    };
    object.put("action", action);
}

fn merge(call: &mut BuiltinCall, result: &mut BuiltinResult) {
    let search = call.search.get_or_insert_default();
    search.status = Some(if result.is_error {
        ToolStatus::Failed
    } else {
        ToolStatus::Completed
    });
    search.sources = std::mem::take(&mut result.sources);
    call.is_error = result.is_error;
}

/// Messages puts a search and its result in separate blocks. Never pair on adjacency.
pub(super) fn join(nodes: &mut [Shared<Node>]) {
    for index in 0..nodes.len() {
        if !matches!(&nodes[index].kind, Kind::BuiltinResult(result) if result.tool == BuiltinTool::WebSearch)
            || nodes[index].layout(ORIGIN).is_some()
        {
            continue;
        }
        let (before, rest) = nodes.split_at_mut(index);
        let Kind::BuiltinResult(result) = &mut rest[0].kind else {
            continue;
        };
        let Some(id) = &result.call_id else { continue };
        let paired = before.iter_mut().rev().find(
            |node| matches!(&node.kind, Kind::BuiltinCall(call) if search_id(call) == Some(id)),
        );
        if let Some(node) = paired
            && let Kind::BuiltinCall(call) = &mut node.kind
        {
            merge(call, result);
            rest[0].kind = Kind::Empty;
        }
    }
}

fn search_id(call: &BuiltinCall) -> Option<&String> {
    call.call_id
        .as_ref()
        .filter(|_| call.tool == BuiltinTool::WebSearch)
}

pub(super) fn separate(node: &Node) -> bool {
    matches!(&node.kind, Kind::BuiltinCall(call) if call.tool == BuiltinTool::WebSearch
        && node.layout(Protocol::Messages).is_some())
}

impl StreamEncoder {
    pub(super) fn search_result(&mut self, mut result: BuiltinResult) -> Result<(), Unsupported> {
        let Some(id) = &result.call_id else {
            return Ok(());
        };
        let paired = self.nodes.values_mut().find(|track| {
            !self.items[track.item].done && matches!(&track.node.kind, Kind::BuiltinCall(call) if search_id(call) == Some(id))
        });
        if let Some(track) = paired
            && let Kind::BuiltinCall(call) = &mut track.node.kind
        {
            merge(call, &mut result);
            track.is_done = true;
            let item = track.item;
            self.close_item(item)?;
        }
        Ok(())
    }
}
