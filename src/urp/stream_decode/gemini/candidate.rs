//! Candidate members accumulated across stream frames: merged metadata (finish reason, token
//! scores, continuation token), citation sources, and grounding (GEM-6, PG5b1).

use super::grounding::{FrameParts, StreamGrounding};
use crate::urp::decode::gemini::{candidate_extra, native_finish_reason, text_bytes};
use crate::urp::{
    FinishReason, GEMINI_CANDIDATE_EXTRA_KEY, Node, TokenLogprob, citations, logprobs,
};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct CandidateAccumulator {
    /// Latest value of every candidate member without its own accumulator; `logprobsResult`
    /// fragments append.
    metadata: Map<String, Value>,
    /// Citation sources whose answer range has not arrived yet.
    sources: Vec<Value>,
    grounding: StreamGrounding,
}

impl CandidateAccumulator {
    pub(super) fn metadata(&self) -> &Map<String, Value> {
        &self.metadata
    }

    /// Records one frame's selected candidate. Members no typed field owns accumulate under
    /// [`GEMINI_CANDIDATE_EXTRA_KEY`] in the response extras.
    pub(super) fn ingest(
        &mut self,
        candidate: &Map<String, Value>,
        frame_parts: &FrameParts,
        output: &[Node],
        extra_body: &mut HashMap<String, Value>,
    ) {
        if let Some(sources) = candidate
            .get("citationMetadata")
            .and_then(|metadata| metadata.get("citationSources"))
            .and_then(Value::as_array)
        {
            self.sources.extend(sources.iter().cloned());
        }
        self.grounding.ingest(candidate, frame_parts);
        self.merge_metadata(candidate, output);
        let metadata = candidate_extra(candidate);
        if !metadata.is_empty()
            && let Some(stored) = stored_candidate_extra(extra_body)
        {
            stored.extend(metadata);
        }
    }

    fn merge_metadata(&mut self, candidate: &Map<String, Value>, output: &[Node]) {
        for (key, value) in candidate {
            if matches!(
                key.as_str(),
                "content" | "groundingMetadata" | "citationMetadata"
            ) || (key == "continuationToken"
                && native_finish_reason(candidate).or_else(|| native_finish_reason(&self.metadata))
                    != Some(FinishReason::Length))
            {
                // Intermediate checkpoints must not become terminal resume tokens.
                continue;
            }
            if key != "logprobsResult" {
                self.metadata.insert(key.clone(), value.clone());
                continue;
            }
            // A cumulative score snapshot replaces earlier fragments; a per-frame fragment
            // appends to them.
            let text: String = output
                .iter()
                .filter_map(|node| match node {
                    Node::Text { content, .. } => Some(content.as_str()),
                    _ => None,
                })
                .collect();
            let tokens: String = value
                .get("chosenCandidates")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|score| score.get("token").and_then(Value::as_str))
                .collect();
            if tokens == text || !self.metadata.contains_key(key) {
                self.metadata.insert(key.clone(), value.clone());
            } else if let (Some(previous), Some(next)) = (
                self.metadata.get_mut(key).and_then(Value::as_object_mut),
                value.as_object(),
            ) {
                for (field, value) in next {
                    if !matches!(field.as_str(), "chosenCandidates" | "topCandidates") {
                        previous.insert(field.clone(), value.clone());
                    } else if let Some(values) = value.as_array()
                        && let Some(stored) = previous
                            .entry(field.clone())
                            .or_insert_with(|| Value::Array(Vec::new()))
                            .as_array_mut()
                    {
                        stored.extend(values.iter().cloned());
                    }
                }
            }
        }
    }

    /// Attaches the citations whose answer text arrived; `terminal` attaches all that remain.
    pub(super) fn attach_citations(&mut self, output: &mut [Node], terminal: bool) {
        let bytes = text_bytes(output);
        let ready: Vec<Value> = self
            .sources
            .extract_if(.., |source| {
                let end = source.get("endIndex").and_then(Value::as_u64);
                terminal || (bytes > 0 && end.is_none_or(|end| end <= bytes))
            })
            .collect();
        if !ready.is_empty() {
            let metadata = json!({ "citationSources": ready });
            citations::attach_gemini(
                &Map::from_iter([("citationMetadata".to_string(), metadata)]),
                output,
            );
        }
        self.grounding.attach(output, terminal);
    }

    /// Replaces the per-frame grounding copy in the response extras with the accumulated
    /// presentation metadata.
    pub(super) fn finish_grounding(&mut self, extra_body: &mut HashMap<String, Value>) {
        let metadata = std::mem::take(&mut self.grounding).into_metadata();
        if !metadata.is_empty() {
            if let Some(stored) = stored_candidate_extra(extra_body) {
                stored.insert("groundingMetadata".into(), Value::Object(metadata));
            }
        } else if let Some(Value::Object(stored)) = extra_body.get_mut(GEMINI_CANDIDATE_EXTRA_KEY) {
            stored.remove("groundingMetadata");
        }
    }

    /// Applies the merged candidate token scores to the terminal output.
    pub(super) fn attach_logprobs(&self, output: &mut [Node]) {
        logprobs::attach_gemini(&self.metadata, output);
    }
}

fn stored_candidate_extra(
    extra_body: &mut HashMap<String, Value>,
) -> Option<&mut Map<String, Value>> {
    extra_body
        .entry(GEMINI_CANDIDATE_EXTRA_KEY.into())
        .or_insert_with(|| json!({}))
        .as_object_mut()
}

/// Token scores a frame's candidate supplies for each of its answer text Parts, keyed by the
/// native Part index.
pub(super) fn frame_text_scores(
    candidate: &Map<String, Value>,
    parts: &[Value],
) -> HashMap<usize, Vec<TokenLogprob>> {
    if !candidate.contains_key("logprobsResult") {
        return HashMap::new();
    }
    let mut indices = Vec::new();
    let mut nodes = Vec::new();
    for (index, part) in parts.iter().enumerate() {
        if part.get("thought").and_then(Value::as_bool) != Some(true)
            && let Some(text) = part.get("text").and_then(Value::as_str)
        {
            indices.push(index);
            nodes.push(Node::assistant_text(text));
        }
    }
    logprobs::attach_gemini(candidate, &mut nodes);
    indices
        .into_iter()
        .zip(nodes)
        .filter_map(|(index, node)| match node {
            Node::Text {
                logprobs: Some(scores),
                ..
            } => Some((index, scores)),
            _ => None,
        })
        .collect()
}
