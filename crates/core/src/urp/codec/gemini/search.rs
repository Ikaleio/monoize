//! Web search is metadata on a candidate rather than a part in the answer.

use super::{ORIGIN, names::ProtoNames};
use crate::urp::{
    BuiltinCall, BuiltinTool, Executor, Kind, Native, Node, Reader, Role, SearchAction,
    SearchSource, Slot, ToolStatus, WebSearch,
    codec::value::{Put, filled, string, strings},
};
use serde_json::{Map, Value, json};

pub(super) fn read(metadata: &mut Reader) -> Option<WebSearch> {
    let queries = metadata.take_spelled(&metadata.name("webSearchQueries"), strings)?;
    Some(WebSearch {
        action: Some(SearchAction::Search {
            query: None,
            queries,
        }),
        status: Some(ToolStatus::Completed),
        sources: Vec::new(),
        results: Vec::new(),
    })
}

/// A candidate's search precedes its answer, not the thoughts that led to it.
pub(super) fn position<'a>(nodes: impl Iterator<Item = &'a Node>) -> usize {
    nodes
        .take_while(|node| matches!(node.kind, Kind::Reasoning(_)))
        .count()
}

pub(super) fn node(search: WebSearch) -> Node {
    Node::new(
        Role::Assistant,
        Kind::BuiltinCall(BuiltinCall {
            tool: BuiltinTool::WebSearch,
            search: Some(Box::new(search)),
            executor: Executor::Provider,
            call_id: None,
            name: None,
            server: None,
            arguments: None,
            is_error: false,
            caller: None,
        }),
    )
}

pub(super) fn source(chunk: &Value, index: usize) -> Option<SearchSource> {
    let _ = chunk.get("web")?.get("uri")?.as_str()?;
    let mut reader = Reader::new(Map::from_iter([
        ("index".into(), index.into()),
        ("chunk".into(), chunk.clone()),
    ]));
    let (url, title) = reader.object("chunk", |chunk| {
        chunk.object("web", |web| {
            (web.take("uri", filled), web.take("title", string))
        })
    })??;
    Some(SearchSource {
        url: url?,
        title,
        encrypted: None,
        native: Some(Native::new(ORIGIN, reader.finish())),
    })
}

#[derive(Debug, Default)]
pub(super) struct Searches {
    pub queries: Vec<String>,
    pub chunks: Vec<(Option<usize>, Value)>,
}

impl Searches {
    pub fn is_empty(&self) -> bool {
        self.queries.is_empty() && self.chunks.is_empty()
    }

    pub fn take(&mut self, node: &mut Node) -> bool {
        // A native toolResponse is a signed part, not a source list for groundingMetadata.
        if matches!(node.kind, Kind::BuiltinCall(_) | Kind::BuiltinResult(_))
            && node.layout(ORIGIN).is_some()
        {
            return false;
        }
        let sources = match &mut node.kind {
            Kind::BuiltinCall(call) if call.search.is_some() => {
                let Some(mut search) = call.search.take() else {
                    return false;
                };
                if let Some(SearchAction::Search { query, queries }) = search.action.take() {
                    if queries.is_empty() {
                        self.queries.extend(query);
                    } else {
                        self.queries.extend(queries);
                    }
                }
                crate::urp::codec::search::results(&mut search)
            }
            Kind::BuiltinResult(result) if result.tool == BuiltinTool::WebSearch => {
                std::mem::take(&mut result.sources)
            }
            _ => return false,
        };
        for source in sources {
            let mut web = Map::new();
            web.put("uri", source.url);
            web.put_some("title", source.title);
            let chunk = json!({"web":web});
            let layout = source.native.and_then(|native| native.into_layout(ORIGIN));
            let Some(layout) = layout else {
                self.chunks.push((None, chunk));
                continue;
            };
            let index = match layout.get("index") {
                Some(Slot::Raw(index)) => index.as_u64().map(|index| index as usize),
                _ => None,
            };
            let mut wrapped = layout.fill(Map::from_iter([("chunk".into(), chunk)]));
            if let Some(chunk) = wrapped.shift_remove("chunk") {
                self.chunks.push((index, chunk));
            }
        }
        true
    }
}
