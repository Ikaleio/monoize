//! Reads and writes a complete response.

use super::write::{Scores, message};
use super::{Form, ORIGIN, errors, message as members, usage};
use crate::urp::{
    ApiError, End, Fallback, FinishReason, Head, Kind, Layout, Losses, Message, Native, Node,
    Phase, Reader, Response, Role, Shared, Slot, Spelling, Status, TokenLogprob, Transcript,
    Unsupported, Usage,
    codec::openai::{logprobs, tier, write_logprobs, write_tier},
    codec::value::{Object, Put, exactly, filled, is_blank, signed, token},
    codec::{Client, Malformed},
};
use serde_json::{Map, Value, json};

/// The answer in one element of `choices`.
struct Choice {
    message: Message,
    nodes: Vec<Node>,
    finish: Option<FinishReason>,
    error: Option<ApiError>,
}

pub fn decode_response(body: Value) -> Result<Response, Malformed> {
    let Value::Object(body) = body else {
        return Err(Malformed::new("chat completion must be object"));
    };
    let mut reader = Reader::new(body);
    let mut choice = None;
    // Only the first answer has a place, see `Request::candidates`.
    let _ = reader.list("choices", |value| match choice {
        Some(_) => Err(value),
        None => {
            let (read, layout) = read_choice(value)?;
            choice = Some(read);
            Ok(((), Slot::Object(layout)))
        }
    });
    let error = errors::read(&mut reader);
    let mut end = End::new(match reader.peek("request_id") {
        // xAI answers a deferred request with nothing but the id to ask for later.
        Some(_) if error.is_none() => Status::Queued,
        _ => Status::Failed,
    });
    if choice.is_none() && error.is_none() && end.status == Status::Failed {
        return Err(Malformed::new("missing choices[0].message"));
    }
    let mut output = Transcript::default();
    if let Some(choice) = choice {
        let id = output.add(choice.message, choice.nodes);
        output.close(id, Role::Assistant);
        end = ending(choice.finish);
        end.error = choice.error;
    }
    if error.is_some() {
        end.error = error;
    }
    if end.error.is_some() {
        end.status = Status::Failed;
    }
    end.usage = read_usage(&mut reader);
    let _ = reader.take("object", exactly("chat.completion"));
    let head = Head {
        id: reader.take("id", filled).unwrap_or_default(),
        model: reader.take("model", filled).unwrap_or_default(),
        requested_model: None,
        created_at: reader.take("created", signed),
        extra: Map::new(),
        native: Some(Native::new(ORIGIN, reader.finish())),
    };
    Ok(Response { head, output, end })
}

fn read_choice(value: Value) -> Result<(Choice, Layout), Value> {
    let error = value.get("error").is_some_and(Value::is_object);
    let object = match value {
        Value::Object(object) if error || object.get("message").is_some_and(Value::is_object) => {
            object
        }
        other => return Err(other),
    };
    let mut choice = Reader::new(object);
    let read = choice.take_slot("message", |value| match value {
        Value::Object(object) => {
            let mut reader = Reader::new(object);
            let _ = reader.take_spelled("role", token);
            let nodes = members::read(&mut reader, &Role::Assistant);
            let message = Message {
                id: reader.take("id", filled),
                phase: reader.take("phase", filled).map(Phase::from),
                native: Some(Native::new(ORIGIN, reader.finish())),
                ..Message::default()
            };
            Ok(((message, nodes), Slot::Typed(Spelling::Plain)))
        }
        other => Err(other),
    });
    let (message, mut nodes) = read.unwrap_or_default();
    read_scores(&mut choice, &mut nodes);
    let calls = has_calls(nodes.iter());
    let finish = choice.take_spelled("finish_reason", |value| {
        token(value).map(|(name, spelling)| (finish_of(&name, calls), spelling))
    });
    let read = Choice {
        message,
        nodes,
        finish,
        error: errors::read(&mut choice),
    };
    Ok((read, choice.finish()))
}

fn has_calls<'a>(mut nodes: impl Iterator<Item = &'a Node>) -> bool {
    nodes.any(|node| matches!(node.kind, Kind::ToolCall(_)))
}

/// Attaches the token scores. They only fit a node that is all of its member.
fn read_scores(choice: &mut Reader, nodes: &mut [Node]) {
    type Scores = fn(&mut Node) -> Option<&mut Vec<TokenLogprob>>;
    let slots: [(&str, &str, Scores); 3] = [
        ("logprobs", "content", |node| match &mut node.kind {
            Kind::Text(text) => Some(&mut text.logprobs),
            _ => None,
        }),
        ("logprobs", "refusal", |node| match &mut node.kind {
            Kind::Refusal(refusal) => Some(&mut refusal.logprobs),
            _ => None,
        }),
        ("reasoning_logprobs", "content", |node| {
            match &mut node.kind {
                Kind::Reasoning(thought) => Some(&mut thought.logprobs),
                _ => None,
            }
        }),
    ];
    // Opening an object again finds it gone, so both lists of `logprobs` are read at once.
    for group in slots.chunk_by(|left, right| left.0 == right.0) {
        choice.group(group[0].0, |scores| {
            for (_, key, field) in group {
                let mut places = nodes.iter_mut().filter_map(field);
                if let (Some(place), None) = (places.next(), places.next()) {
                    *place = logprobs(scores, key);
                }
            }
        });
    }
}

/// Reads the counts and the tier, which stands next to them.
pub(super) fn read_usage(reader: &mut Reader) -> Option<Usage> {
    let mut usage = reader.take("usage", usage::read)?;
    usage.service.tier = tier(ORIGIN, reader);
    Some(usage)
}

/// Some providers end an answer that calls tools with `stop`.
pub(super) fn finish_of(name: &str, calls: bool) -> FinishReason {
    match name {
        "stop" if calls => FinishReason::ToolCalls,
        "function_call" => FinishReason::ToolCalls,
        "sensitive" => FinishReason::ContentFilter,
        "model_length" => FinishReason::ContextLimit,
        name => FinishReason::from(name.to_owned()),
    }
}

/// The end of an answer with this reason.
pub(super) fn ending(finish: Option<FinishReason>) -> End {
    let status = match &finish {
        Some(FinishReason::Length | FinishReason::ContentFilter | FinishReason::ContextLimit) => {
            Status::Incomplete
        }
        Some(FinishReason::Other(name)) if name.as_str() == errors::FINISH => Status::Failed,
        _ => Status::Completed,
    };
    End {
        finish,
        ..End::new(status)
    }
}

/// The name of a finish reason of another protocol.
pub(super) fn finish_name(
    finish: Option<&FinishReason>,
    calls: bool,
    function_call: bool,
) -> &'static str {
    match finish {
        Some(FinishReason::ToolCalls) | None if function_call => "function_call",
        Some(FinishReason::ToolCalls) => "tool_calls",
        None if calls => "tool_calls",
        Some(
            FinishReason::Length
            | FinishReason::ContextLimit
            | FinishReason::Paused
            | FinishReason::Compaction,
        ) => "length",
        Some(FinishReason::ContentFilter | FinishReason::Refusal) => "content_filter",
        Some(FinishReason::Stop | FinishReason::StopSequence | FinishReason::Other(_)) | None => {
            "stop"
        }
    }
}

/// The name for the model that answered: the one that the client asked for, or the fallback of the
/// client that took over.
pub(super) fn known_model<'a>(model: &'a str, client: &Client<'a>) -> &'a str {
    match &client.request.fallback {
        Some(Fallback::Models(models)) if models.iter().any(|entry| entry.model == model) => model,
        _ => client.model,
    }
}

pub(super) fn completion_id(id: String) -> String {
    match id.is_empty() {
        true => format!("chatcmpl-{}", uuid::Uuid::new_v4().simple()),
        false => id,
    }
}

pub(super) fn created(at: Option<i64>) -> i64 {
    at.unwrap_or_else(|| jiff::Timestamp::now().as_second())
}

pub fn encode_response(
    response: Response,
    client: &Client<'_>,
    losses: &mut Losses,
) -> Result<Value, Unsupported> {
    let Response { head, output, end } = response;
    let Head {
        id,
        model,
        // The model that answered stands in its place.
        requested_model: _,
        created_at,
        extra,
        native,
    } = head;
    let End {
        // The finish reason or the error says it.
        status: _,
        finish,
        stop_sequence: _,
        mut error,
        usage,
        retracted: _,
        continuation: _,
    } = end;
    let layout = native
        .and_then(|native| native.into_layout(ORIGIN))
        .unwrap_or_default();
    let native = !layout.is_empty();
    let mut object = Map::new();
    let answered = !native || matches!(layout.get("choices"), Some(Slot::List(_)));
    let in_choice = choice_layout(&layout).is_some_and(|choice| choice.is_typed("error"));
    if let Some(error) = error.take_if(|_| !in_choice) {
        object.put("error", errors::write(error));
        // The protocol has no other form for a failed answer.
        if !native {
            object.extend(extra);
            return Ok(Value::Object(object));
        }
    }
    if answered {
        let form = Form::client(client);
        let empty = Layout::default();
        let layout = choice_layout(&layout).unwrap_or(&empty);
        let choice = write_choice(output, finish, error, layout, &form, losses)?;
        object.put("choices", vec![choice]);
    }
    if !native || !id.is_empty() {
        object.put("id", completion_id(id));
    }
    if !native || layout.is_typed("object") {
        object.put("object", "chat.completion");
    }
    if !native || created_at.is_some() {
        object.put("created", created(created_at));
    }
    if !native || layout.is_typed("model") {
        object.put("model", known_model(&model, client));
    }
    if let Some(usage) = usage {
        write_usage(usage, &layout, &mut object);
    }
    let mut body = layout.fill(object);
    body.extend(extra);
    Ok(Value::Object(body))
}

pub(super) fn write_usage(mut usage: Usage, layout: &Layout, object: &mut Object) {
    let tier = usage.service.tier.take();
    // A tier that this protocol has no name for is no fault of the answer.
    write_tier(ORIGIN, tier, layout, object, &mut Losses::default());
    object.put("usage", usage::write(usage));
}

/// The layout of the choice that the typed answer came from.
pub(super) fn choice_layout(layout: &Layout) -> Option<&Layout> {
    let Some(Slot::List(choices)) = layout.get("choices") else {
        return None;
    };
    choices.iter().find_map(|slot| match slot {
        Slot::Object(layout) => Some(layout),
        _ => None,
    })
}

/// Whether a stream frame brings the finish reason.
pub fn is_ending(frame: &Layout) -> bool {
    let finish = choice_layout(frame).and_then(|choice| choice.get("finish_reason"));
    matches!(finish, Some(Slot::Raw(Value::String(reason))) if !reason.is_empty())
}

/// Whether a stream frame brings a piece of another answer than the first, which stays in the
/// layout.
pub fn has_other_answer(native: &Native) -> bool {
    let choices = native
        .layout(ORIGIN)
        .and_then(|layout| layout.get("choices"));
    let Some(Slot::List(choices)) = choices else {
        return false;
    };
    // Every answer starts with a frame that only names its role.
    let speaks = |choice: &Value| {
        let delta = choice.get("delta").and_then(Value::as_object);
        delta.is_some_and(|delta| {
            let mut members = delta.iter();
            members.any(|(name, value)| name != "role" && !is_blank(value))
        })
    };
    choices
        .iter()
        .any(|slot| matches!(slot, Slot::Raw(choice) if speaks(choice)))
}

fn write_choice(
    output: Transcript,
    finish: Option<FinishReason>,
    error: Option<ApiError>,
    layout: &Layout,
    form: &Form<'_>,
    losses: &mut Losses,
) -> Result<Value, Unsupported> {
    let native = !layout.is_empty();
    let calls = has_calls(output.iter());
    let function_call = output.iter().any(super::calls::is_function_call);
    let Transcript { messages, nodes } = output;
    let written = message(
        joined(messages.into_iter().map(Shared::into_inner)),
        Role::Assistant,
        nodes.into_iter().map(Shared::into_inner).collect(),
        Map::new(),
        form,
        losses,
    )?;
    let mut choice = Map::new();
    if !native {
        choice.put("index", 0);
        choice.put("logprobs", Value::Null);
    }
    if let Some(written) = written {
        if !native || layout.is_typed("message") {
            choice.put("message", written.object);
        }
        write_scores(written.scores, native, &mut choice);
    }
    let same = |name: &str| finish.as_ref() == Some(&finish_of(name, calls));
    let name = match (layout.token("finish_reason", same), &finish) {
        (Some(name), _) => Some(name),
        (None, None) if native => None,
        (None, Some(FinishReason::Other(name))) if native => Some(name.as_str()),
        _ => Some(finish_name(finish.as_ref(), calls, function_call)),
    };
    choice.put_some("finish_reason", name);
    choice.put_some("error", error.map(errors::write));
    Ok(Value::Object(choice))
}

/// The one message of the answer. A phase holds for all of it only when every part agrees.
fn joined(mut messages: impl Iterator<Item = Message>) -> Message {
    let mut first = messages.next().unwrap_or_default();
    if messages.any(|message| message.phase != first.phase) {
        first.phase = None;
    }
    first
}

/// Some providers leave out the list that has no scores, but the protocol wants both.
pub(super) fn write_scores(scores: Scores, native: bool, choice: &mut Object) {
    let Scores {
        content,
        refusal,
        reasoning,
    } = scores;
    let list = |scores: Vec<TokenLogprob>| match scores.is_empty() {
        true => Value::Null,
        false => write_logprobs(scores).into(),
    };
    if !content.is_empty() || !refusal.is_empty() {
        let mut scores = Map::new();
        for (key, scores_of) in [("content", content), ("refusal", refusal)] {
            if !native || !scores_of.is_empty() {
                scores.put(key, list(scores_of));
            }
        }
        choice.put("logprobs", scores);
    }
    if !reasoning.is_empty() {
        choice.put("reasoning_logprobs", json!({"content": list(reasoning)}));
    }
}
