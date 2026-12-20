//! The terminal snapshot of a live stream (GEM-9, GEM-10, STR-8d): `ResponseDone.output`
//! reconciled with the Parts already on the wire, then the terminal frame.

use super::GeminiStreamEncoder;
use super::wire::node_parts;
use crate::urp::encode::gemini::{encode_response_checked, is_prompt_block_response};
use crate::urp::{
    FinishReason, Node, ResponseOutcome, ResponseStatus, TerminalNode, UrpResponse, Usage,
};
use serde_json::Value;
use std::collections::HashMap;

impl GeminiStreamEncoder {
    pub(super) fn on_response_done(
        &mut self,
        outcome: Option<ResponseOutcome>,
        finish_reason: Option<FinishReason>,
        usage: Option<Usage>,
        output: Vec<TerminalNode>,
        extra_body: HashMap<String, Value>,
    ) -> Result<Vec<Value>, String> {
        if outcome.as_ref().is_some_and(|outcome| {
            matches!(
                outcome.status,
                ResponseStatus::InProgress | ResponseStatus::Queued
            )
        }) {
            return Err("Gemini terminal output cannot have an active response outcome".into());
        }
        // GEM-10: a completed snapshot without a finish reason ends with STOP.
        let finish_reason = finish_reason.or_else(|| {
            outcome
                .as_ref()
                .is_none_or(|outcome| outcome.status == ResponseStatus::Completed)
                .then_some(FinishReason::Stop)
        });
        let claims: Vec<Option<u32>> =
            TerminalNode::resolve(&output, |index| self.nodes.contains_key(&index))
                .map(|(claim, _)| claim)
                .collect();
        let mut output = TerminalNode::into_nodes(output);
        let positions = claims
            .into_iter()
            .zip(&mut output)
            .map(|(claim, node)| {
                let slot = &self.nodes[&claim?];
                slot.project(node, &self.wire);
                slot.position
            })
            .collect();
        let response = UrpResponse {
            outcome,
            id: self.id.clone(),
            model: self.options.logical_model.clone(),
            created_at: None,
            output,
            finish_reason,
            usage,
            extra_body,
        };
        let mut terminal = encode_response_checked(&response, &self.options.logical_model)?;
        if terminal.get("error").is_some() {
            return Ok(vec![terminal]);
        }
        let mut candidates = Vec::new();
        if is_prompt_block_response(&response) {
            if !self.wire.is_empty() {
                return Err("Gemini cannot retract emitted content for a prompt block".into());
            }
        } else {
            if self.native_terminal {
                self.wire.begin_native_terminal();
            }
            candidates = self.emit_terminal_nodes(positions, &response.output)?;
        }
        if let Some(candidate) = terminal
            .get_mut("candidates")
            .and_then(Value::as_array_mut)
            .and_then(|candidates| candidates.first_mut())
            .and_then(Value::as_object_mut)
        {
            self.wire.finish_annotations(candidate);
            // A native terminal can carry a single empty text Part (thought-only
            // continuation). It has no live fragment to reconstruct it from.
            if !self.native_terminal || !self.wire.is_empty() || !candidates.is_empty() {
                candidate.remove("content");
            }
            if self.native_terminal {
                // Only unsent suffixes belong here, not the complete response text. The
                // reconciled terminal already contains the cumulative annotations.
                for mut fragment in candidates.drain(..) {
                    let Some(content) = fragment.get_mut("content") else {
                        continue;
                    };
                    if let Some(previous) = candidate.get_mut("content") {
                        if let (Some(parts), Some(more)) = (
                            previous["parts"].as_array_mut(),
                            content["parts"].as_array_mut(),
                        ) {
                            parts.append(more);
                        }
                    } else {
                        candidate.insert("content".into(), content.take());
                    }
                }
            }
        }
        // Splitting a combined text frame must never repeat the finish reason or usage.
        if self.native_terminal
            && self.options.wire.sse_max_frame_length.is_some_and(|limit| {
                crate::upstream::serialized_json_len(&terminal).saturating_add(6) > limit
            })
            && let Some(content) = terminal
                .pointer_mut("/candidates/0")
                .and_then(Value::as_object_mut)
                .and_then(|candidate| candidate.remove("content"))
        {
            candidates.push(serde_json::json!({"content":content}));
        }
        let mut frames = self.candidate_frames(candidates);
        frames.push(terminal);
        Ok(frames)
    }

    /// Emits what the wire lacks of each terminal node. `positions` holds the wire position of
    /// every node that already has Parts there. Those nodes must all remain, because an emitted
    /// Part cannot be retracted; any other node may only follow the last of them.
    fn emit_terminal_nodes(
        &mut self,
        positions: Vec<Option<usize>>,
        output: &[Node],
    ) -> Result<Vec<Value>, String> {
        if positions.iter().flatten().count() < self.wire.len() {
            return Err("Gemini cannot delete a Part that was already emitted".into());
        }
        let last_emitted = positions.iter().rposition(Option::is_some);
        let mut candidates = Vec::new();
        for (entry, (mut position, node)) in positions.into_iter().zip(output).enumerate() {
            if position.is_some() || last_emitted.is_none_or(|last| entry > last) {
                self.wire
                    .emit_complete(&mut position, node, &mut candidates)?;
            } else if !node_parts(node)?.is_empty() {
                return Err("Gemini cannot insert a Part before a later emitted Part".into());
            }
        }
        Ok(candidates)
    }
}
