//! Optional presentation for clients that only keep the text of an answer. A separate final part
//! leaves every annotation range intact and follows the normal text-delta path in a stream.

use super::ORIGIN;
use crate::urp::{BuiltinTool, CitationSource, Kind, Node, Role};
use std::collections::HashSet;
use std::fmt::Write;

pub(super) fn block<'a>(nodes: impl Iterator<Item = &'a Node>) -> Option<Node> {
    let mut searched = false;
    let mut texts = Vec::new();
    for node in nodes {
        match &node.kind {
            Kind::BuiltinCall(call) if call.tool == BuiltinTool::WebSearch => {
                searched |= node.layout(ORIGIN).is_none();
            }
            Kind::Text(text) if node.role == Role::Assistant => texts.push(text),
            _ => {}
        }
    }
    if !searched {
        return None;
    }
    let mut seen = HashSet::new();
    let mut links = String::new();
    for citation in texts.iter().flat_map(|text| &text.citations) {
        let CitationSource::Url { url, title } = &citation.source else {
            continue;
        };
        if !seen.insert(url) || texts.iter().any(|text| text.text.contains(url)) {
            continue;
        }
        let Some(href) = address(url) else { continue };
        let label = title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(url);
        links.push_str(if links.is_empty() { "\n\n" } else { " · " });
        links.push('[');
        for ch in label.trim().chars().take(100) {
            if "\\[]()*_`~<>!&".contains(ch) {
                links.push('\\');
            }
            links.push(if ch.is_control() { ' ' } else { ch });
        }
        let _ = write!(links, "]({href})");
    }
    (!links.is_empty()).then(|| Node::text(Role::Assistant, links))
}

fn address(url: &str) -> Option<String> {
    if url.chars().any(char::is_control) {
        return None;
    }
    let parsed = reqwest::Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return None;
    }
    let mut href = String::with_capacity(parsed.as_str().len());
    for ch in parsed.as_str().chars() {
        if "()<>\\ ".contains(ch) {
            let _ = write!(href, "%{:02X}", ch as u32);
        } else {
            href.push(ch);
        }
    }
    Some(href)
}
