//! Apply only history edits for which the gateway has the same units as the client.

use crate::urp::{ContextEdit, Kind, Node, Request, Role, ThinkingHistory, ToolStatus, Transcript};
use std::collections::HashSet;

pub(super) fn apply(request: &mut Request) {
    for edit in std::mem::take(&mut request.context_edits) {
        match edit {
            ContextEdit::ClearThinking { keep } => {
                if let ThinkingHistory::Turns(keep) = keep.unwrap_or(ThinkingHistory::Turns(1)) {
                    clear_thinking(&mut request.input, keep);
                }
            }
            ContextEdit::ClearTools {
                after_calls,
                keep,
                clear_inputs,
                exclude,
            } => {
                clear_tools(
                    &mut request.input,
                    after_calls,
                    keep.unwrap_or(3),
                    clear_inputs.unwrap_or(false),
                    exclude.as_deref().unwrap_or_default(),
                );
            }
        }
    }
}

fn clear_thinking(input: &mut Transcript, keep: u64) {
    // A user message containing only tool results continues the same assistant turn.
    let mut remaining = keep;
    let mut end = input.nodes.len();
    for run in input.nodes.chunk_by(|a, b| a.msg == b.msg).rev() {
        end -= run.len();
        if run.iter().any(|node| node.role == Role::User) {
            remaining = remaining.saturating_sub(1);
            if remaining == 0 {
                break;
            }
        }
    }
    let mut index = 0;
    input.nodes.retain(|node| {
        let before = index < end;
        index += 1;
        !before || !matches!(node.kind, Kind::Reasoning(_))
    });
}

fn clear_tools(
    input: &mut Transcript,
    after: u64,
    keep: u64,
    clear_inputs: bool,
    exclude: &[String],
) {
    // A call with even one running result is exempt, including all later results for that id.
    let running: HashSet<_> = input
        .iter()
        .filter_map(|node| match &node.kind {
            Kind::ToolResult(result) if result.status == Some(ToolStatus::Running) => {
                result.call_id.as_ref()
            }
            _ => None,
        })
        .collect();
    let mut calls: Vec<_> = input
        .iter()
        .filter_map(|node| match &node.kind {
            Kind::ToolCall(call) if !exclude.contains(&call.name) => {
                call.call_id.as_ref().filter(|id| !running.contains(id))
            }
            _ => None,
        })
        .collect();
    if calls.len() as u64 <= after.max(keep) {
        return;
    }
    calls.truncate(calls.len() - keep as usize);
    let old: HashSet<_> = calls.into_iter().cloned().collect();
    for node in &mut input.nodes {
        let clear = match &node.kind {
            Kind::ToolCall(call) if clear_inputs => call.call_id.as_ref(),
            Kind::ToolResult(result) => result.call_id.as_ref(),
            _ => None,
        };
        if !clear.is_some_and(|id| old.contains(id)) {
            continue;
        }
        match &mut node.kind {
            Kind::ToolCall(call) => call.arguments = Some("{}".into()),
            Kind::ToolResult(result) => {
                result.output.clear();
                result
                    .output
                    .push(Node::text(Role::Tool, "[Tool result cleared]"));
            }
            _ => unreachable!(),
        }
    }
}
