//! Streamed grounding accumulation (GEM-6, PG5b2). Chunks accumulate in arrival order; each
//! support attaches once its text and its chunks arrived.

use crate::urp::{Node, citations};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

/// The output position of the first node of each native Part of one frame:
/// `(output node index, text bytes the node held before this frame's fragment)`.
pub(super) type FrameParts = HashMap<usize, (usize, u64)>;

#[derive(Default)]
pub(super) struct StreamGrounding {
    chunks: Vec<Value>,
    /// Supports that wait for text or chunks, each with the output position of its Part.
    supports: Vec<(Value, (usize, u64))>,
    /// A support attached, so typed citations own the chunks.
    attached: bool,
    metadata: Map<String, Value>,
}

impl StreamGrounding {
    pub(super) fn ingest(&mut self, candidate: &Map<String, Value>, frame_parts: &FrameParts) {
        let Some(grounding) = candidate
            .get("groundingMetadata")
            .and_then(Value::as_object)
        else {
            return;
        };
        if let Some(chunks) = grounding.get("groundingChunks").and_then(Value::as_array) {
            self.chunks.extend(chunks.iter().cloned());
        }
        self.metadata.extend(
            grounding
                .iter()
                .filter(|(key, _)| !matches!(key.as_str(), "groundingChunks" | "groundingSupports"))
                .map(|(key, value)| (key.clone(), value.clone())),
        );
        for support in grounding
            .get("groundingSupports")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(segment) = support.get("segment").and_then(Value::as_object) else {
                continue;
            };
            let part = segment
                .get("partIndex")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize;
            // Without its Part in the frame, a support addresses the accumulated output.
            let position = frame_parts.get(&part).copied().unwrap_or((part, 0));
            self.supports.push((support.clone(), position));
        }
    }

    /// Attaches each support whose segment and chunks arrived. `terminal` stops waiting for
    /// chunks.
    pub(super) fn attach(&mut self, output: &mut [Node], terminal: bool) {
        let mut ready = Vec::new();
        for (mut support, position) in std::mem::take(&mut self.supports) {
            let chunks_arrived = support
                .get("groundingChunkIndices")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_u64)
                .all(|index| index < self.chunks.len() as u64);
            match resolve_segment(output, position, &support["segment"]) {
                Some((node, start, end)) if terminal || chunks_arrived => {
                    let segment = &mut support["segment"];
                    segment["partIndex"] = json!(node);
                    segment["startIndex"] = json!(start);
                    segment["endIndex"] = json!(end);
                    ready.push(support);
                }
                _ => self.supports.push((support, position)),
            }
        }
        if ready.is_empty() {
            return;
        }
        self.attached = true;
        let grounding = json!({"groundingChunks": self.chunks, "groundingSupports": ready});
        citations::attach_gemini(
            &Map::from_iter([("groundingMetadata".to_string(), grounding)]),
            output,
        );
    }

    /// The presentation members. They keep chunks that no support cited.
    pub(super) fn into_metadata(self) -> Map<String, Value> {
        let mut metadata = self.metadata;
        if !self.attached && !self.chunks.is_empty() {
            metadata.insert("groundingChunks".into(), Value::Array(self.chunks));
        }
        metadata
    }
}

/// Resolves a streamed grounding segment to `(output node index, start, end)` byte offsets.
///
/// Gemini does not document whether streamed offsets are relative to the frame Part or to the
/// accumulated text. The reading that reproduces the segment text wins, then a search for that
/// text. A segment without text uses the first reading that fits into the node.
fn resolve_segment(
    output: &[Node],
    (node, offset): (usize, u64),
    segment: &Value,
) -> Option<(usize, u64, u64)> {
    let content = |node: usize| match output.get(node) {
        Some(Node::Text { content, .. }) => Some(content.as_str()),
        _ => None,
    };
    let start = segment
        .get("startIndex")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let mut readings = [start.saturating_add(offset), start].into_iter();
    let Some(text) = segment
        .get("text")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
    else {
        let length = segment.get("endIndex")?.as_u64()?.checked_sub(start)?;
        let bytes = content(node)?.len() as u64;
        return readings
            .map(|start| (node, start, start.saturating_add(length)))
            .find(|(_, _, end)| *end <= bytes);
    };
    let length = text.len() as u64;
    let matches = |start: &u64| {
        content(node)
            .and_then(|content| content.get(usize::try_from(*start).ok()?..))
            .is_some_and(|rest| rest.starts_with(text))
    };
    if let Some(start) = readings.find(matches) {
        return Some((node, start, start + length));
    }
    std::iter::once(node)
        .chain((0..output.len()).rev().filter(|other| *other != node))
        .find_map(|node| {
            let start = content(node)?.find(text)? as u64;
            Some((node, start, start + length))
        })
}
