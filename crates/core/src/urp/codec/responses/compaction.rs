//! A triggered Responses compaction replaces history. Never publish an item until the entire
//! answer, including the stop reason, is known to be usable.

use super::ORIGIN;
use crate::error::{AppError, AppResult};
use crate::urp::{
    Compaction, FinishReason, Kind, Node, Protocol, Response, Role, Sealed, Status, Transcript,
    codec::{messages, seal},
};
use axum::http::StatusCode;
use serde_json::Value;

fn failed() -> AppError {
    AppError::new(
        StatusCode::BAD_GATEWAY,
        "compaction_failed",
        "The model did not return a complete, non-empty summary. Keep the original history and retry compaction.",
    )
}

/// Reduces a foreign answer to one typed checkpoint. Native windows retain their other items.
pub(crate) fn checkpoint(response: &mut Response, model: &str) -> AppResult<()> {
    let end = &mut response.end;
    let native = response.head.native.as_ref().map(|n| n.origin());
    if native == Some(ORIGIN) {
        // A URP relay can have selected the native protocol. The client judges its answer.
        return Ok(());
    }
    let normal = end.status == Status::Completed && matches!(end.finish, Some(FinishReason::Stop));
    if end.error.is_some() || end.retracted {
        return Err(failed());
    }
    let mut nodes = std::mem::take(&mut response.output.nodes);
    nodes.retain(|node| !matches!(node.kind, Kind::Reasoning(_) | Kind::Empty));
    let node = if native == Some(Protocol::Messages) {
        if !(normal || end.finish == Some(FinishReason::Compaction)) || nodes.len() != 1 {
            return Err(failed());
        }
        let node = nodes.pop().unwrap().into_inner();
        if !matches!(&node.kind, Kind::Compaction(block) if block.has_content()) {
            return Err(failed());
        }
        signed(node, model)
    } else {
        if !normal {
            return Err(failed());
        }
        let mut summary = String::new();
        for node in nodes {
            match node.into_inner().kind {
                Kind::Text(text) if summary.is_empty() => summary = text.text,
                Kind::Text(text) => summary.push_str(&text.text),
                _ => return Err(failed()),
            }
        }
        if summary.trim().is_empty() {
            return Err(failed());
        }
        compact(Compaction {
            summary: Some(summary),
            ..Compaction::default()
        })
    };
    response.output = Transcript::new([], [node]);
    // The same stop reason for an automatic context edit normally means a paused generation.
    end.status = Status::Completed;
    end.finish = Some(FinishReason::Stop);
    Ok(())
}

fn compact(block: Compaction) -> Node {
    Node::new(Role::Assistant, Kind::Compaction(block))
}

/// Wrap just once, after history has seen the typed answer and before a stream repeats the item.
pub(crate) fn seal_checkpoint(response: &mut Response, model: &str) -> AppResult<()> {
    if response
        .head
        .native
        .as_ref()
        .is_some_and(|n| n.origin() == ORIGIN)
    {
        return Ok(());
    }
    let node = response.output.nodes.pop().ok_or_else(failed)?.into_inner();
    let (origin, payload) = if node.layout(Protocol::Messages).is_some() {
        (
            Protocol::Messages,
            messages::checkpoint(node).ok_or_else(failed)?,
        )
    } else {
        let Kind::Compaction(block) = node.kind else {
            return Err(failed());
        };
        // The gateway, not the model that wrote the text, issued the portable checkpoint.
        (ORIGIN, Value::String(block.summary.ok_or_else(failed)?))
    };
    let state = seal::checkpoint(payload, model, origin).map_err(|_| failed())?;
    let node = compact(Compaction {
        sealed: Some(Sealed::new(ORIGIN, state)),
        ..Compaction::default()
    });
    response.output.nodes.push(node.into());
    Ok(())
}

// The signature inside a checkpoint is the issuer's own, even if it looks like an envelope.
// Both explicit replay and previous_response_id run through the history decoder.
fn signed(mut node: Node, model: &str) -> Node {
    node.msg = None;
    if let Kind::Compaction(block) = &mut node.kind {
        for state in block.sealed.iter_mut().chain(&mut node.signature) {
            state.model.get_or_insert_with(|| model.to_owned());
        }
    }
    node
}

pub(super) fn restore(value: &mut Value) -> Option<Node> {
    if !seal::enveloped(value.as_str()?) {
        return None;
    }
    match seal::open_checkpoint(value) {
        Some((Protocol::Messages, model, value))
            if value.get("type").is_some_and(|v| v == "compaction") =>
        {
            Some(signed(messages::read_checkpoint(value), &model))
        }
        Some((ORIGIN, _, Value::String(summary))) => Some(compact(Compaction {
            summary: Some(summary),
            ..Compaction::default()
        })),
        Some((ORIGIN, _, Value::Object(mut relay))) => {
            // The next gateway owns these bytes. Keep the item's id and native layout, but
            // never open the inner envelope here, even if it contains a portable summary.
            *value = relay.shift_remove("encrypted_content").unwrap_or_default();
            if value.as_str().is_some_and(seal::enveloped) {
                return None;
            }
            Some(compact(Compaction::default()))
        }
        // A damaged or wrong-kind envelope is never usable as a native summary.
        _ => Some(compact(Compaction::default())),
    }
}
