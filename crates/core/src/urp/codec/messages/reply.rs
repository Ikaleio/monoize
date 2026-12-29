//! Writes a complete response, and the parts of it that a stream repeats.

use super::response::{finish_of, stop_reason_of};
use super::track::is_fragment;
use super::write::{Side, content, typed};
use super::{ORIGIN, error, usage};
use crate::urp::{
    ApiError, End, Fallback, FinishReason, Head, Kind, Layout, Losses, Node, Owner, Reasoning,
    ReasoningText, Response, Role, Shared, Status, ToolCall, Unsupported, Usage,
    codec::value::{Object, Put},
    codec::{Client, adapt},
    tool_call_json::parse_tool_call_json,
};
use serde_json::{Map, Value, json};

pub fn encode_response(
    response: Response,
    client: &Client<'_>,
    losses: &mut Losses,
) -> Result<Value, Unsupported> {
    let Response { head, output, end } = response;
    if let Some(error) = failure(&end) {
        return Ok(write_failure(head, end, error, losses));
    }
    let answered = head.model.clone();
    let shown = shown_model(&head, client.model, client.request.fallback.as_ref()).to_owned();
    let (mut object, layout, extra) = write_head(head, shown);
    let layout = layout.unwrap_or_default();
    let mut seen = Seen::default();
    output.iter().for_each(|node| seen.add(&node.kind));
    let mut nodes = output.nodes;
    if end.status == Status::Incomplete {
        nodes.retain(|node| !is_cut_off(node));
    }
    let nodes = adapt::join_reasoning(nodes).into_iter();
    let nodes = with_carriers(join_fragments(nodes.map(Shared::into_inner).collect()));
    let side = Side::Client {
        issuer: client.issuer(&answered),
    };
    let written = content(nodes, layout.spelling("content"), side, losses)?;
    if written.is_some() || layout.get("content").is_none() || layout.is_typed("content") {
        object.put("content", written.unwrap_or_else(|| json!([])));
    }
    let mut usage = write_end(end, seen, &layout, &mut object, losses);
    super::search::count(seen.searches, &mut usage);
    if let Some(usage) = usage.or_else(|| layout.is_empty().then(Usage::default)) {
        object.put("usage", usage::write(usage, losses));
    }
    let mut body = layout.fill(object);
    body.extend(extra);
    Ok(Value::Object(body))
}

/// Whether a limit ended the answer inside the arguments of the call. There is nothing to run then,
/// and the stop reason tells the client why.
fn is_cut_off(node: &Node) -> bool {
    let Kind::ToolCall(ToolCall {
        arguments: Some(arguments),
        ..
    }) = &node.kind
    else {
        return false;
    };
    !arguments.trim().is_empty() && parse_tool_call_json(arguments).is_err()
}

/// An upstream may send a successful response with no answer at all. A refusal or a limit
/// also permits an empty message, but already tells the client why it stopped.
pub(super) fn missing_answer(end: &End) -> Option<ApiError> {
    (end.status == Status::Completed && matches!(end.finish, None | Some(FinishReason::Stop))).then(
        || ApiError {
            status: Some(502),
            class: Some("api_error".into()),
            message: Some("the upstream returned an empty answer".into()),
            ..ApiError::default()
        },
    )
}

/// The error behind a response without a usable answer.
pub(super) fn failure(end: &End) -> Option<ApiError> {
    let reason = match end.status {
        Status::Failed => "the upstream response failed",
        Status::Cancelled => "the upstream response was cancelled",
        _ => return None,
    };
    let mut error = end.error.clone().unwrap_or_default();
    error.message.get_or_insert_with(|| reason.to_owned());
    Some(error)
}

fn write_failure(head: Head, end: End, error: ApiError, losses: &mut Losses) -> Value {
    let layout = head.native.and_then(|native| native.into_layout(ORIGIN));
    let layout = layout.unwrap_or_default();
    let mut object = typed("error");
    object.put("error", error::write(error));
    if let Some(usage) = end.usage.filter(|_| layout.is_typed("usage")) {
        object.put("usage", usage::write(usage, losses));
    }
    Value::Object(layout.fill(object))
}

/// The model name for the client. It hears of another model only when it asked for a fallback.
pub(super) fn shown_model<'a>(
    head: &'a Head,
    asked: &'a str,
    fallback: Option<&Fallback>,
) -> &'a str {
    let took_over = match fallback {
        Some(Fallback::Provider) => !head.model.is_empty(),
        Some(Fallback::Models(models)) => models.iter().any(|entry| entry.model == head.model),
        None => false,
    };
    if took_over { &head.model } else { asked }
}

/// Writes the message object without its content and its end. The members of the operator come
/// last, because they win.
pub(super) fn write_head(head: Head, model: String) -> (Object, Option<Layout>, Object) {
    let Head {
        id,
        model: _,
        requested_model: _,
        // The protocol does not say when a response was made.
        created_at: _,
        extra,
        native,
    } = head;
    let layout = native.and_then(|native| native.into_layout(ORIGIN));
    let mut object = Map::new();
    if !id.is_empty() {
        object.put("id", id);
    } else if layout.is_none() {
        object.put("id", format!("msg_{}", uuid::Uuid::new_v4().simple()));
    }
    object.put("type", "message");
    object.put("role", "assistant");
    object.put("model", model);
    (object, layout, extra)
}

/// Content that decides the stop reason when the upstream names none that this protocol has.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct Seen {
    pub searches: u64,
    called: bool,
    refused: bool,
}

impl Seen {
    pub fn add(&mut self, kind: &Kind) {
        if matches!(kind, Kind::BuiltinCall(call) if call.search.as_ref().is_some_and(|search| search.status == Some(crate::urp::ToolStatus::Completed)))
        {
            self.searches += 1;
        }
        self.called |= matches!(kind, Kind::ToolCall(_));
        self.refused |= matches!(kind, Kind::Refusal(_));
    }
}

/// Writes why the message ended, and hands back the usage. `layout` is that of the object that holds
/// the stop reason.
pub(super) fn write_end(
    end: End,
    seen: Seen,
    layout: &Layout,
    object: &mut Object,
    losses: &mut Losses,
) -> Option<Usage> {
    let End {
        status,
        finish,
        stop_sequence,
        // Only a response without an answer has one, see `failure`.
        error: _,
        usage,
        // The client already has every node that the final output leaves out.
        retracted: _,
        continuation,
    } = end;
    if continuation.is_some() {
        losses.add(Owner::Message, None, "continuation");
    }
    let native = !layout.is_empty();
    let token = layout.token("stop_reason", |name| Some(finish_of(name)) == finish);
    let reason = match (token, &finish) {
        (Some(token), _) => Some(token),
        (None, None) if native => None,
        (None, Some(FinishReason::Other(name))) if native => Some(name.as_str()),
        (None, finish) => Some(stop_reason(finish.as_ref(), &status, seen)),
    };
    object.put_some("stop_reason", reason);
    if native {
        object.put_some("stop_sequence", stop_sequence);
        return usage;
    }
    object.put("stop_sequence", stop_sequence);
    if reason == Some("refusal") {
        let details = json!({"type": "refusal", "category": null, "explanation": null});
        object.put("stop_details", details);
    }
    usage
}

fn stop_reason(finish: Option<&FinishReason>, status: &Status, seen: Seen) -> &'static str {
    match finish {
        Some(FinishReason::ContentFilter) => "refusal",
        Some(FinishReason::Stop | FinishReason::Other(_)) | None => match seen {
            Seen { refused: true, .. } => "refusal",
            Seen { called: true, .. } => "tool_use",
            _ if *status == Status::Incomplete => "max_tokens",
            _ => "end_turn",
        },
        Some(finish) => stop_reason_of(finish).unwrap_or("end_turn"),
    }
}

fn join_fragments(nodes: Vec<Node>) -> Vec<Node> {
    let mut joined: Vec<Node> = Vec::with_capacity(nodes.len());
    for mut node in nodes {
        let open = joined
            .last_mut()
            .filter(|last| is_fragment(&node) && last.signature.is_none());
        let words = open.map(|last| (&mut last.kind, &mut last.signature));
        match (words, &mut node.kind) {
            (Some((Kind::Text(held), signature)), Kind::Text(more)) => {
                held.text.push_str(&more.text);
                held.citations.append(&mut more.citations);
                *signature = node.signature;
            }
            (Some((Kind::Reasoning(held), signature)), Kind::Reasoning(more))
                if held.sealed.is_none() =>
            {
                join_words(&mut held.text, &more.text);
                join_words(&mut held.summary, &more.summary);
                *signature = node.signature;
            }
            _ => joined.push(node),
        }
    }
    joined
}

fn join_words(held: &mut Vec<ReasoningText>, more: &[ReasoningText]) {
    for part in more {
        match held.last_mut() {
            Some(last) => last.text.push_str(&part.text),
            None => held.push(part.clone()),
        }
    }
}

/// A signature on anything but a thought has no member here. It travels in a thought without words,
/// which stands before a tool call and after any other block. The request encoder of the issuer
/// finds its owner by the same rule.
pub(super) fn carrier(node: &mut Node) -> Option<Node> {
    let own = matches!(node.kind, Kind::Compaction(_));
    let signature = node.signature.take_if(|_| !own)?;
    let thought = Reasoning {
        sealed: Some(signature),
        ..Reasoning::default()
    };
    Some(Node::new(Role::Assistant, Kind::Reasoning(thought)))
}

fn with_carriers(nodes: Vec<Node>) -> Vec<Node> {
    let mut carried = Vec::with_capacity(nodes.len());
    for mut node in nodes {
        let carrier = carrier(&mut node);
        let leads = matches!(node.kind, Kind::ToolCall(_));
        let (before, after) = if leads {
            (carrier, None)
        } else {
            (None, carrier)
        };
        carried.extend(before);
        carried.push(node);
        carried.extend(after);
    }
    carried
}
