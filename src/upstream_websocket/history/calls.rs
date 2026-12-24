//! Proves which tool calls a request left out.
//!
//! No upstream accepts a call without its result in the input, so `compat` removes such calls. The
//! response that a turn continues still holds them. The turn may only continue it when the request
//! named exactly the same calls before.

use super::snapshot::{CallSink, Digest};
use crate::payload::{self, Payload};
use crate::urp::{Kind, Native, Node, Request, compat::request};
use serde_json::json;
use std::collections::BTreeMap;

/// Writes everything that a client repeats of a call. `None` for a call that the model did not
/// finish.
pub(super) fn write_call(
    sink: &mut CallSink,
    node: &Node,
    payload: Option<&Payload>,
) -> Option<()> {
    let Kind::ToolCall(call) = &node.kind else {
        return None;
    };
    call.call_id.as_ref()?;
    let unknown = node.native.as_ref().map(Native::unknown);
    let mut unknown: BTreeMap<_, _> = unknown.into_iter().flatten().collect();
    if unknown
        .remove("status")
        .is_some_and(|status| status != "completed")
    {
        return None;
    }
    let call = json!([node.id, call, node.signature, unknown]);
    payload::write_json_sorted(sink, &call, payload).ok()
}

/// The digest of the calls that `compat` is about to remove from the request.
pub(crate) fn unanswered_calls(request: &Request) -> Option<Digest> {
    let payload = payload::current().filter(|payload| !payload.is_empty());
    let mut calls = request::unanswered_calls(&request.input.nodes).peekable();
    calls.peek()?;
    let mut sink = CallSink::new();
    for call in calls {
        write_call(&mut sink, call, payload.as_deref())?;
    }
    Some(sink.finish())
}
