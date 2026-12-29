//! Reads and writes a complete response object, and the parts of it that a stream repeats.

use super::conversation::write_output;
use super::items::{self, Side};
use super::write::Receiver;
use super::{ORIGIN, echo, error, new_id, usage};
use crate::urp::{
    End, Executor, FinishReason, Head, Kind, Layout, Losses, Native, Node, Reader, Response, Slot,
    Spelling, Status, Transcript, Unsupported,
    codec::value::{Object, Put, exactly, filled, signed, token},
    codec::{Client, Malformed},
};
use jiff::Timestamp;
use serde_json::{Map, Value};

const REASONS: [(&str, FinishReason); 5] = [
    ("max_output_tokens", FinishReason::Length),
    ("content_filter", FinishReason::ContentFilter),
    ("context_length_exceeded", FinishReason::ContextLimit),
    ("pause_turn", FinishReason::Paused),
    ("compaction", FinishReason::Compaction),
];

pub fn decode_response(body: Value) -> Result<Response, Malformed> {
    let Value::Object(body) = body else {
        return Err(Malformed::new("responses response must be object"));
    };
    // A failed request gets nothing but its error.
    if !["output", "status", "error"]
        .iter()
        .any(|key| body.contains_key(*key))
    {
        return Err(Malformed::new(
            "responses response without output and status",
        ));
    }
    let mut reader = Reader::new(body);
    let mut output = Transcript::default();
    for item in take_output(&mut reader).unwrap_or_default() {
        items::push(item, Side::Output, &mut output);
    }
    let text = answer_text(&output);
    // An SDK adds this copy of the answer.
    let _ = reader.take("output_text", |value| {
        (value == text).then_some(()).ok_or(value)
    });
    let implied = match reader.peek("error") {
        Some(Value::Object(_)) => Status::Failed,
        _ => Status::Completed,
    };
    let waits = output.iter().any(waits_for_client);
    let end = read_end(&mut reader, implied, waits);
    let mut head = read_head(&mut reader);
    head.native = Some(Native::new(ORIGIN, reader.finish()));
    Ok(Response { head, output, end })
}

/// The items of the output. `None` when the object has no list of them.
pub(super) fn take_output(reader: &mut Reader) -> Option<Vec<Value>> {
    if reader.peek("output")? == &Value::Array(Vec::new()) {
        return Some(Vec::new());
    }
    reader.take_spelled("output", |value| match value {
        Value::Array(items) => Ok((items, Spelling::List)),
        other => Err(other),
    })
}

fn answer_text(output: &Transcript) -> String {
    let texts = output.iter().filter_map(|node| match &node.kind {
        Kind::Text(text) => Some(text.text.as_str()),
        _ => None,
    });
    texts.collect()
}

pub(super) fn read_head(reader: &mut Reader) -> Head {
    let _ = reader.take("object", exactly("response"));
    Head {
        id: reader.take("id", filled).unwrap_or_default(),
        model: reader.take("model", filled).unwrap_or_default(),
        created_at: reader
            .take("created_at", signed)
            .or_else(|| reader.take("created", signed)),
        ..Head::default()
    }
}

/// Reads how a response ended. `waits` tells whether its output has a call for the client.
/// `implied` is the status of an object that names none.
pub(super) fn read_end(reader: &mut Reader, implied: Status, waits: bool) -> End {
    let status = reader.take("status", filled).map(Status::from);
    let mut end = End::new(status.unwrap_or(implied));
    if end.status == Status::Completed {
        end.finish = Some(match waits {
            true => FinishReason::ToolCalls,
            false => FinishReason::Stop,
        });
    } else {
        end.finish = reader
            .object("incomplete_details", |details| {
                details.take_spelled("reason", |value| {
                    token(value).map(|(name, spelling)| (finish_reason(&name), spelling))
                })
            })
            .flatten();
        end.error = reader.take_slot("error", error::read);
    }
    end.usage = usage::read(reader);
    end
}

pub(super) fn waits_for_client(node: &Node) -> bool {
    match &node.kind {
        Kind::ToolCall(_) => true,
        Kind::BuiltinCall(call) => call.executor == Executor::Client,
        _ => false,
    }
}

fn finish_reason(name: &str) -> FinishReason {
    let known = REASONS.iter().find(|(reason, _)| *reason == name);
    known.map_or_else(
        || FinishReason::from(name.to_owned()),
        |(_, finish)| finish.clone(),
    )
}

/// What an answer has to know about the client that gets it.
#[derive(Debug)]
pub(super) struct Recipient {
    pub search_links: bool,
    /// The model name that the client asked for.
    model: String,
    /// What the client continued, and whether it wanted to continue this answer. The gateway may
    /// have asked the provider for something else.
    previous_id: Option<String>,
    store: Option<bool>,
}

impl Recipient {
    pub fn new(client: &Client<'_>) -> Self {
        let history = &client.request.history;
        Self {
            model: client.model.to_owned(),
            search_links: client.responses_search_links,
            previous_id: history.previous_id.clone(),
            store: history.store,
        }
    }
}

pub fn encode_response(
    response: Response,
    client: &Client<'_>,
    losses: &mut Losses,
) -> Result<Value, Unsupported> {
    let Response {
        mut head,
        mut output,
        end,
    } = response;
    let layout = head
        .native
        .take()
        .and_then(|native| native.into_layout(ORIGIN));
    let model = std::mem::take(&mut head.model);
    if client.responses_search_links
        && layout.is_none()
        && let Some(links) = super::links::block(output.iter())
    {
        output.nodes.push(links.into());
    }
    let text = layout
        .as_ref()
        .is_some_and(|layout| layout.is_typed("output_text"))
        .then(|| answer_text(&output));
    let status = item_status(&end.status);
    let items = write_output(
        output,
        Receiver::Client(client.issuer(&model)),
        status,
        losses,
    )?;
    let recipient = Recipient::new(client);
    if layout.is_none() && client.request.compaction == Some(crate::urp::Compact::Window) {
        let mut window = Map::new();
        window.put(
            "id",
            if head.id.is_empty() {
                new_id("resp")
            } else {
                head.id
            },
        );
        window.put("object", "response.compaction");
        window.put("created_at", head.created_at.unwrap_or_else(now));
        window.put("output", items);
        window.put_some(
            "safety_identifier",
            client.request.safety_identifier.as_deref(),
        );
        if let Some(usage) = end.usage {
            usage::write(usage, &Layout::default(), &mut window, losses);
        }
        return Ok(Value::Object(window));
    }
    let (mut object, extra) = members(head, end, items, &recipient, layout.as_ref(), losses);
    object.put_some("output_text", text);
    let mut body = match layout {
        Some(layout) => layout.fill(object),
        None => {
            let mut body = echo::controls(client.request);
            body.extend(object);
            body
        }
    };
    body.extend(extra);
    Ok(Value::Object(body))
}

/// The status of an item that was cut short, or finished, along with its response.
pub(super) fn item_status(status: &Status) -> &'static str {
    match status {
        Status::Incomplete | Status::Failed | Status::Cancelled => "incomplete",
        Status::Queued | Status::InProgress => "in_progress",
        Status::Completed | Status::Other(_) => "completed",
    }
}

/// Writes the members of the response object around its items, and returns those of the operator
/// apart. `layout` is that of the object, or `None` when the provider speaks another protocol.
pub(super) fn members(
    head: Head,
    end: End,
    items: Vec<Value>,
    recipient: &Recipient,
    layout: Option<&Layout>,
    losses: &mut Losses,
) -> (Object, Object) {
    let (mut object, extra) = write_head(head, recipient, layout);
    let output = layout.map(|layout| layout.get("output"));
    match output {
        // The provider told the output in the stream only, and the client got it there.
        Some(None | Some(Slot::Raw(Value::Null))) => {}
        Some(Some(Slot::Raw(_))) if items.is_empty() => {}
        _ => object.put("output", items),
    }
    write_end(end, layout, &mut object, losses);
    (object, extra)
}

/// Writes what a response knows from its start.
pub(super) fn write_head(
    head: Head,
    recipient: &Recipient,
    layout: Option<&Layout>,
) -> (Object, Object) {
    let has = |key| layout.is_none_or(|layout| layout.is_typed(key));
    let repeats = |key| layout.is_none_or(|layout| layout.get(key).is_some());
    let Head {
        id,
        // The client knows the model by the name that it asked for.
        model: _,
        requested_model: _,
        created_at,
        extra,
        native: _,
    } = head;
    let mut object = Map::new();
    if has("id") {
        let given = Some(id).filter(|id| !id.is_empty());
        object.put("id", given.unwrap_or_else(|| new_id("resp")));
    }
    if has("object") {
        object.put("object", "response");
    }
    if has("created_at") || has("created") {
        object.put("created_at", created_at.unwrap_or_else(now));
    }
    if has("model") {
        object.put("model", recipient.model.as_str());
    }
    if repeats("previous_response_id") {
        object.put("previous_response_id", recipient.previous_id.as_deref());
    }
    if repeats("store") {
        object.put_some("store", recipient.store);
    }
    (object, extra)
}

pub(super) fn now() -> i64 {
    Timestamp::now().as_second()
}

fn write_end(end: End, layout: Option<&Layout>, object: &mut Object, losses: &mut Losses) {
    let foreign = layout.is_none();
    let empty = Layout::default();
    let layout = layout.unwrap_or(&empty);
    let End {
        mut status,
        finish,
        // The protocol does not name the sequence that matched.
        stop_sequence: _,
        error,
        usage,
        // The output says it.
        retracted: _,
        continuation: _,
    } = end;
    if foreign {
        // A pause has no status of its own, and the client must not take it for the end.
        if matches!(
            finish,
            Some(FinishReason::Paused | FinishReason::Compaction)
        ) {
            status = Status::Incomplete;
        }
        let done = status == Status::Completed;
        object.put("completed_at", done.then(now));
        object.put("error", Value::Null);
        object.put("incomplete_details", Value::Null);
        object.put("usage", Value::Null);
    }
    if status == Status::Incomplete || layout.nested("incomplete_details").is_some() {
        let mut details = Map::new();
        details.put_some("reason", finish.map(|finish| reason(&finish, layout)));
        object.put("incomplete_details", details);
    }
    if let Some(error) = error {
        object.put("error", error::write(error));
    } else if foreign && status == Status::Failed {
        object.put("error", failure());
    }
    if foreign || layout.is_typed("status") {
        object.put("status", status.as_str());
    }
    if let Some(usage) = usage {
        usage::write(usage, layout, object, losses);
    }
}

fn reason(finish: &FinishReason, layout: &Layout) -> String {
    let native = layout
        .nested("incomplete_details")
        .and_then(|details| details.token("reason", |name| finish_reason(name) == *finish));
    // Messages calls it a refusal when its filter ends an answer.
    let finish = match finish {
        FinishReason::Refusal => &FinishReason::ContentFilter,
        finish => finish,
    };
    let known = REASONS.iter().find(|(_, known)| known == finish);
    native
        .or(known.map(|(name, _)| *name))
        .unwrap_or_else(|| finish.as_str())
        .to_owned()
}

/// A failed response always says why.
fn failure() -> Object {
    let mut error = Map::new();
    error.put("code", "server_error");
    error.put(
        "message",
        "The provider reported a failure without a reason.",
    );
    error
}
