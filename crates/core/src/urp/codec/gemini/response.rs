//! Reads and writes a complete response.

use super::annotations::{self, Answer, Cited, Place};
use super::names::{ProtoNames, fill};
use super::request::{MODEL_PREFIX, read_message};
use super::write::{Receiver, part};
use super::{ORIGIN, usage};
use crate::urp::{
    ApiError, Citation, End, FinishReason, Head, Kind, Layout, Losses, Native,
    Place as MessagePlace, Reader, Response, Role, Shared, Slot, Spelling, Status, TokenLogprob,
    Transcript, Unsupported,
    codec::failure::{self, BAD_GATEWAY, Reason},
    codec::value::{Object, Parsed, Put, filled, is_blank, token},
    codec::{Client, Malformed},
};
use jiff::Timestamp;
use serde_json::{Map, Value, json};

/// Errors by HTTP status.
const ERRORS: [(u16, &str); 11] = [
    (400, "INVALID_ARGUMENT"),
    (401, "UNAUTHENTICATED"),
    (403, "PERMISSION_DENIED"),
    (404, "NOT_FOUND"),
    (409, "ABORTED"),
    (429, "RESOURCE_EXHAUSTED"),
    (499, "CANCELLED"),
    (500, "INTERNAL"),
    (501, "UNIMPLEMENTED"),
    (503, "UNAVAILABLE"),
    (504, "DEADLINE_EXCEEDED"),
];

pub fn decode_response(body: Value) -> Result<Response, Malformed> {
    let Value::Object(body) = body else {
        return Err(Malformed::new("Gemini response must be an object"));
    };
    let mut reader = Reader::new(body);
    if let Some(error) = reader.peek("error").filter(|error| !error.is_null()) {
        let message = error.get("message").and_then(Value::as_str);
        return Err(Malformed::new(
            message.unwrap_or("Gemini returned an error without a message"),
        ));
    }
    let chosen = chosen(&reader);
    if chosen.is_none() && blocked(&reader).is_none() {
        return Err(Malformed::new("Gemini response has no candidates"));
    }
    let mut head = Head::default();
    read_head(&mut reader, &mut head);
    let mut output = Transcript::default();
    let mut end = None;
    if let Some(chosen) = chosen {
        let mut index = 0;
        reader.list("candidates", |candidate| {
            index += 1;
            match candidate {
                Value::Object(object) if index - 1 == chosen => {
                    let mut reader = Reader::new(object);
                    output = read_candidate(&mut reader);
                    end = read_end(&reader, has_calls(&output));
                    take_end(&mut reader);
                    Ok(((), Slot::Object(reader.finish())))
                }
                other => Err(other),
            }
        });
    }
    if end.is_none() && blocked(&reader).is_some() {
        end = Some(blocked_end());
        reader.group(&reader.name("promptFeedback"), |feedback| {
            let _ = feedback.take_spelled(&feedback.name("blockReason"), token);
        });
    }
    let mut end = end.unwrap_or_else(|| End::new(Status::InProgress));
    end.usage = reader.take(&reader.name("usageMetadata"), usage::read);
    head.native = Some(Native::new(ORIGIN, reader.finish()));
    Ok(Response { head, output, end })
}

/// The position of the candidate that a response holds. The others stay in the layout.
fn chosen(reader: &Reader) -> Option<usize> {
    let candidates = reader.peek("candidates")?.as_array()?;
    let first = |candidate: &Value| match candidate {
        Value::Object(candidate) => is_first(candidate.get("index")),
        _ => false,
    };
    let first = candidates.iter().position(first);
    first.or((!candidates.is_empty()).then_some(0))
}

/// Whether the `index` of a candidate means the first answer. The provider leaves out a zero.
pub(super) fn is_first(index: Option<&Value>) -> bool {
    index.is_none_or(|index| index == 0)
}

/// Why the provider refused the prompt. There is no answer then.
pub(super) fn blocked(reader: &Reader) -> Option<&str> {
    let feedback = reader.peek(&reader.name("promptFeedback"))?;
    let reason = feedback.get("blockReason");
    let reason = reason.or_else(|| feedback.get("block_reason"))?.as_str();
    reason.filter(|reason| !matches!(*reason, "" | "BLOCK_REASON_UNSPECIFIED"))
}

pub(super) fn blocked_end() -> End {
    End {
        finish: Some(FinishReason::ContentFilter),
        ..End::new(Status::Incomplete)
    }
}

/// Reads what is known about the response so far.
pub(super) fn read_head(reader: &mut Reader, head: &mut Head) {
    if let Some(id) = reader.take(&reader.name("responseId"), filled) {
        head.id = id;
    }
    if let Some(model) = reader.take(&reader.name("modelVersion"), filled) {
        head.model = match model.strip_prefix(MODEL_PREFIX) {
            Some(bare) => bare.to_owned(),
            None => model,
        };
    }
    let created = reader.take_spelled(&reader.name("createTime"), created_at);
    head.created_at = created.or(head.created_at);
}

fn seconds(time: &str) -> Option<i64> {
    let time: Timestamp = time.parse().ok()?;
    Some(time.as_second())
}

fn created_at(value: Value) -> Parsed<(i64, Spelling)> {
    match value.as_str().and_then(seconds) {
        Some(created) => token(value).map(|(_, spelling)| (created, spelling)),
        None => Err(value),
    }
}

/// Gives a response an id when its provider sent none. A layout without the member hides it.
pub(super) fn name(head: &mut Head) {
    if head.id.is_empty() {
        head.id = uuid::Uuid::new_v4().simple().to_string();
    }
}

/// Writes the members that every frame repeats. `layout` is how the object arrived.
pub(super) fn write_head(head: &Head, model: &str, layout: Option<&Layout>) -> Object {
    let has = |name: &'static str| layout.is_none_or(|layout| layout.is_typed(&layout.name(name)));
    let mut object = Map::new();
    if has("modelVersion") {
        object.put("modelVersion", model);
    }
    if has("responseId") {
        object.put("responseId", head.id.as_str());
    }
    // A client of another provider cannot know this member.
    if let (Some(created), Some(layout)) = (head.created_at, layout) {
        let key = layout.name("createTime");
        let native = layout.token(&key, |time| seconds(time) == Some(created));
        let default = || {
            Timestamp::from_second(created)
                .ok()
                .map(|time| time.to_string())
        };
        if layout.is_typed(&key) {
            object.put_some("createTime", native.map(str::to_owned).or_else(default));
        }
    }
    object
}

fn has_calls(output: &Transcript) -> bool {
    output
        .iter()
        .any(|node| matches!(node.kind, Kind::ToolCall(_)))
}

fn read_candidate(candidate: &mut Reader) -> Transcript {
    let mut transcript = Transcript::default();
    let _ = candidate.take("content", |value| match value {
        Value::Object(content) => {
            let owner = Some(Role::Assistant);
            read_message(content, MessagePlace::Conversation, owner, &mut transcript);
            Ok(())
        }
        other => Err(other),
    });
    let mut answer = Answer::default();
    for (part, node) in transcript.nodes.iter().enumerate() {
        if let Kind::Text(text) = &node.kind {
            answer.texts.push((part as u32, text));
            answer.parts.push(Place {
                part,
                node: part as u32,
                base: 0,
                length: text.text.len(),
            });
        }
    }
    let mut search = None;
    let citations = annotations::read_citations(candidate, &answer, &mut Vec::new(), &mut search);
    let logprobs = annotations::read_logprobs(candidate, &answer);
    for (node, citation) in citations {
        if let Kind::Text(text) = &mut transcript.nodes[node as usize].kind {
            text.citations.push(citation);
        }
    }
    for (node, scores) in logprobs {
        if let Kind::Text(text) = &mut transcript.nodes[node as usize].kind {
            text.logprobs = scores;
        }
    }
    if let Some(mut node) = search {
        let at = super::search::position(transcript.iter());
        node.msg = transcript.nodes.first().and_then(|part| part.msg);
        transcript.nodes.insert(at, node.into());
    }
    transcript
}

/// Finish reasons that mean a filter.
const FILTERS: [&str; 11] = [
    "SAFETY",
    "RECITATION",
    "LANGUAGE",
    "BLOCKLIST",
    "PROHIBITED_CONTENT",
    "SPII",
    "IMAGE_SAFETY",
    "IMAGE_PROHIBITED_CONTENT",
    "IMAGE_RECITATION",
    "ESCALATION",
    "PUP_LIMITED_DISABLED",
];

/// The end that a native finish reason means. `None` for a failure, which has a reason of its own.
fn finish_of(reason: &str, calls: bool) -> Option<FinishReason> {
    Some(match reason {
        "STOP" if calls => FinishReason::ToolCalls,
        "STOP" => FinishReason::Stop,
        // A continuation resumes an answer that ran into the limit of one request.
        "MAX_TOKENS" | "CONTINUATION" => FinishReason::Length,
        reason if FILTERS.contains(&reason) => FinishReason::ContentFilter,
        _ => return None,
    })
}

fn text_of(reader: &Reader, name: &'static str) -> Option<String> {
    let text = reader.peek(&reader.name(name))?.as_str()?;
    (!text.is_empty()).then(|| text.to_owned())
}

/// Looks at how a candidate ended. `None` while it goes on.
pub(super) fn read_end(candidate: &Reader, calls: bool) -> Option<End> {
    let reason = text_of(candidate, "finishReason")?;
    if reason == "FINISH_REASON_UNSPECIFIED" {
        return None;
    }
    let finish = finish_of(&reason, calls);
    let mut end = End::new(match finish {
        Some(FinishReason::Stop | FinishReason::ToolCalls) => Status::Completed,
        Some(_) => Status::Incomplete,
        None => Status::Failed,
    });
    if finish.is_none() {
        end.error = Some(ApiError {
            code: Some(reason),
            message: text_of(candidate, "finishMessage"),
            native: Some(Native::new(ORIGIN, Layout::default())),
            ..ApiError::default()
        });
    }
    end.finish = finish;
    end.continuation = text_of(candidate, "continuationToken");
    Some(end)
}

/// Takes the members that [`read_end`] read.
fn take_end(candidate: &mut Reader) {
    let Some(reason) = text_of(candidate, "finishReason") else {
        return;
    };
    if reason == "FINISH_REASON_UNSPECIFIED" {
        return;
    }
    let _ = candidate.take_spelled(&candidate.name("finishReason"), token);
    let _ = candidate.take(&candidate.name("continuationToken"), filled);
    if finish_of(&reason, false).is_none() {
        let _ = candidate.take(&candidate.name("finishMessage"), filled);
    }
}

/// Whether the error only repeats the finish reason of a candidate.
fn is_finish(error: &ApiError) -> bool {
    let native = error.native.as_ref();
    native.is_some_and(|native| native.origin() == ORIGIN) && error.status.is_none()
}

/// The error behind an end without an answer, unless a candidate can express it.
pub(super) fn failure(end: &mut End) -> Option<ApiError> {
    let error = match (&end.status, &end.error) {
        (Status::Failed | Status::Cancelled, Some(error)) if is_finish(error) => return None,
        (Status::Failed, _) => end.error.take().unwrap_or_default(),
        (Status::Cancelled, _) => ApiError {
            status: Some(499),
            ..end.error.take().unwrap_or_default()
        },
        _ => return None,
    };
    Some(error)
}

/// Writes how an answer ended into its candidate. `layout` is how that one arrived.
pub(super) fn write_end(end: End, layout: Option<&Layout>, candidate: &mut Object) {
    let End {
        status,
        finish,
        // The protocol does not say which one it was.
        stop_sequence: _,
        error,
        usage: _,
        retracted: _,
        continuation,
    } = end;
    if let Some(error) = error.filter(is_finish) {
        candidate.put_some("finishReason", error.code);
        candidate.put_some("finishMessage", error.message);
        return;
    }
    let calls = finish == Some(FinishReason::ToolCalls);
    let native = layout.and_then(|layout| {
        layout.token(&layout.name("finishReason"), |reason| {
            finish_of(reason, calls) == finish
        })
    });
    let reason = native.or(match (&finish, &status) {
        (Some(FinishReason::Stop | FinishReason::StopSequence | FinishReason::ToolCalls), _) => {
            Some("STOP")
        }
        (Some(FinishReason::Length | FinishReason::ContextLimit), _) => Some("MAX_TOKENS"),
        (Some(FinishReason::ContentFilter | FinishReason::Refusal), _) => Some("SAFETY"),
        (Some(_), _) => Some("OTHER"),
        (None, Status::Completed) if layout.is_none() => Some("STOP"),
        (None, Status::Incomplete) if layout.is_none() => Some("MAX_TOKENS"),
        (None, _) => None,
    });
    candidate.put_some("finishReason", reason);
    candidate.put_some("continuationToken", continuation);
}

/// The nested layout of the candidate that the response holds.
pub(super) fn candidate_layout(layout: &Layout) -> Option<&Layout> {
    let Some(Slot::List(slots)) = layout.get("candidates") else {
        return None;
    };
    slots.iter().find_map(|slot| match slot {
        Slot::Object(candidate) => Some(candidate),
        _ => None,
    })
}

/// Whether a stream frame brings a piece of another answer than the first, which stays in the
/// layout.
pub fn has_other_answer(native: &Native) -> bool {
    let speaks = |candidate: &Value| {
        let parts = candidate
            .pointer("/content/parts")
            .and_then(Value::as_array);
        let mut parts = parts.into_iter().flatten().filter_map(Value::as_object);
        parts.any(|part| !part.values().all(is_blank))
    };
    let candidates = native
        .layout(ORIGIN)
        .and_then(|layout| layout.get("candidates"));
    match candidates {
        // The frame has nothing of the first answer.
        Some(Slot::Raw(Value::Array(candidates))) => candidates.iter().any(speaks),
        Some(Slot::List(slots)) => slots
            .iter()
            .any(|slot| matches!(slot, Slot::Raw(candidate) if speaks(candidate))),
        _ => false,
    }
}

pub fn encode_response(
    response: Response,
    client: &Client<'_>,
    losses: &mut Losses,
) -> Result<Value, Unsupported> {
    let Response {
        mut head,
        output,
        mut end,
    } = response;
    if let Some(error) = failure(&mut end) {
        return Ok(error_body(error, None));
    }
    let native = head.native.take();
    let layout = native.and_then(|native| native.into_layout(ORIGIN));
    name(&mut head);
    let mut object = write_head(&head, client.model, layout.as_ref());
    let usage = end.usage.take();
    object.put_some("usageMetadata", usage.map(usage::write));

    let own = layout.as_ref().and_then(candidate_layout);
    let feedback = layout.as_ref().and_then(|layout| {
        let feedback = layout.nested(&layout.name("promptFeedback"))?;
        let key = feedback.name("blockReason");
        feedback.token(&key, |_| true)
    });
    if let Some(reason) = feedback.filter(|_| end == blocked_end()) {
        object.put("promptFeedback", json!({"blockReason": reason}));
    } else {
        let mut candidate = Map::new();
        write_answer(output, own, client, &mut candidate, losses)?;
        write_end(end, own, &mut candidate);
        if own.is_none() {
            candidate.put("index", 0);
        }
        object.put("candidates", vec![candidate]);
    }
    let mut body = fill(layout.unwrap_or_default(), object);
    body.extend(head.extra);
    Ok(Value::Object(body))
}

/// A text whose citations are written after the content.
struct Written {
    node: u32,
    part: usize,
    before: usize,
    text: String,
    citations: Vec<Citation>,
}

fn write_answer(
    output: Transcript,
    layout: Option<&Layout>,
    client: &Client<'_>,
    candidate: &mut Object,
    losses: &mut Losses,
) -> Result<(), Unsupported> {
    let Transcript {
        mut messages,
        nodes,
    } = output;
    let mut parts = Vec::with_capacity(nodes.len());
    let mut searches = super::search::Searches::default();
    let mut texts: Vec<Written> = Vec::new();
    let mut logprobs: Vec<TokenLogprob> = Vec::new();
    let mut before = 0;
    let receiver = Receiver::Client {
        issuer: client.issuer(client.model),
    };
    for (index, mut node) in (0..).zip(nodes.into_iter().map(Shared::into_inner)) {
        if searches.take(&mut node.kind) {
            continue;
        }
        let length = match &mut node.kind {
            Kind::Text(text) => {
                logprobs.append(&mut text.logprobs);
                if !text.citations.is_empty() {
                    texts.push(Written {
                        node: index,
                        part: parts.len(),
                        before,
                        text: text.text.clone(),
                        citations: std::mem::take(&mut text.citations),
                    });
                }
                text.text.len()
            }
            Kind::Refusal(refusal) => refusal.text.len(),
            _ => 0,
        };
        before += length;
        parts.extend(part(node, receiver, losses)?);
    }
    let content = messages
        .first_mut()
        .and_then(|message| message.native.take());
    let content = content.and_then(|native| native.into_layout(ORIGIN));
    if !parts.is_empty() || layout.is_none() || content.is_some() {
        candidate.put("content", write_content(parts, content));
    }
    let cited = texts.iter_mut().flat_map(|written| {
        let citations = std::mem::take(&mut written.citations);
        let written = &*written;
        citations.into_iter().map(|citation| Cited {
            citation,
            node: written.node,
            text: &written.text,
            part: Some(written.part),
            before: written.before,
        })
    });
    let cited = cited.collect();
    annotations::write_citations(cited, searches, layout, &mut Vec::new(), candidate, losses);
    annotations::write_logprobs(&logprobs, layout, candidate);
    Ok(())
}

/// Writes the content object of an answer. `layout` is how it arrived.
pub(super) fn write_content(mut parts: Vec<Value>, layout: Option<Layout>) -> Object {
    let mut object = Map::new();
    if layout.as_ref().is_none_or(|layout| layout.is_typed("role")) {
        object.put("role", "model");
    }
    let single = layout
        .as_ref()
        .is_some_and(|layout| layout.spelling("parts") == Some(&Spelling::Plain));
    if single && parts.len() == 1 {
        object.put("parts", parts.remove(0));
    } else if !parts.is_empty() || layout.is_none() {
        object.put("parts", parts);
    }
    match layout {
        Some(layout) => layout.fill(object),
        None => object,
    }
}

/// Reads the error object of a stream frame.
pub(super) fn read_error(value: Value) -> Parsed<ApiError> {
    let Value::Object(object) = value else {
        return Err(value);
    };
    let mut reader = Reader::new(object);
    let status = reader.take("code", |value| {
        let status = value.as_u64().and_then(|code| u16::try_from(code).ok());
        status
            .filter(|status| (400..600).contains(status))
            .ok_or(value)
    });
    Ok(ApiError {
        status,
        class: reader.take("status", filled),
        code: reader
            .peek("details")
            .is_some_and(is_long_quota)
            .then(|| "enforced_spend_limit_reached".to_owned()),
        message: reader.take("message", filled),
        native: Some(Native::new(ORIGIN, reader.finish())),
        ..ApiError::default()
    })
}

/// Whether the details name a quota that does not come back within minutes.
fn is_long_quota(details: &Value) -> bool {
    let details = details.as_array().into_iter().flatten();
    let violations = details.filter_map(|detail| detail["violations"].as_array());
    let mut quotas = violations
        .flatten()
        .filter_map(|quota| quota["quotaId"].as_str());
    quotas.any(|quota| quota.contains("PerDay") || quota.contains("PerMonth"))
}

pub fn decode_error(mut body: Value) -> ApiError {
    // A stream without SSE is a list, also when it only holds an error.
    if let Some(only) = body.as_array_mut().filter(|list| list.len() == 1) {
        body = only.remove(0);
    }
    failure::decode(ORIGIN, body, |value| {
        read_error(value).map(|error| (error, Slot::Typed(Spelling::Plain)))
    })
}

pub fn encode_error(error: ApiError) -> (u16, Value) {
    failure::encode(ORIGIN, error, write_with_status, |_| {})
}

/// Whether a frame told the client how the answer ended.
pub fn is_ending(frame: &Layout) -> bool {
    let finish = candidate_layout(frame).and_then(|candidate| raw(candidate, "finishReason"));
    let blocked = raw(frame, "promptFeedback").and_then(|feedback| {
        let camel = feedback.get("blockReason");
        camel.or_else(|| feedback.get("block_reason"))
    });
    let mut reasons = finish.into_iter().chain(blocked).filter_map(Value::as_str);
    reasons.any(|reason| !reason.is_empty() && !reason.ends_with("_UNSPECIFIED"))
}

fn raw<'a>(layout: &'a Layout, name: &'static str) -> Option<&'a Value> {
    match layout.get(&layout.name(name)) {
        Some(Slot::Raw(value)) => Some(value),
        _ => None,
    }
}

/// Writes an error as a body or a frame of its own. `frame` is how that one arrived.
pub(super) fn error_body(error: ApiError, frame: Option<Layout>) -> Value {
    let error = Map::from_iter([(
        "error".to_owned(),
        Value::Object(write_with_status(error).1),
    )]);
    Value::Object(frame.unwrap_or_default().fill(error))
}

fn write_with_status(error: ApiError) -> (u16, Object) {
    let reason = Reason::of(&error);
    let ApiError {
        status,
        class,
        code,
        message,
        // The provider names a bad member in the message.
        param: _,
        // Only Responses has headers in a body.
        headers: _,
        native,
        body: _,
    } = error;
    let layout = native.and_then(|native| native.into_layout(ORIGIN));
    let mut object = Map::new();
    if let Some(layout) = layout {
        object.put_some("code", status);
        object.put_some("message", message);
        object.put_some("status", class);
        return (status.unwrap_or(BAD_GATEWAY), layout.fill(object));
    }
    let by_reason = reason.map(|reason| match reason {
        Reason::TooLong => 400,
        Reason::Quota | Reason::RateLimit => 429,
        Reason::Overload => 503,
    });
    let status = by_reason
        .or(status)
        .or_else(|| status_of(class.as_deref()?))
        .or_else(|| status_of(code.as_deref()?))
        .unwrap_or(BAD_GATEWAY);
    let known = ERRORS.iter().find(|(known, _)| *known == status);
    let default = if status < 500 {
        "INVALID_ARGUMENT"
    } else {
        "INTERNAL"
    };
    object.put("code", status);
    let message = message.unwrap_or_else(|| "The upstream response failed.".to_owned());
    object.put("status", known.map_or(default, |(_, name)| name));
    if reason == Some(Reason::Quota) {
        let failure = json!({
            "@type": "type.googleapis.com/google.rpc.QuotaFailure",
            "violations": [{"description": message}],
        });
        object.put("details", vec![failure]);
    }
    object.put("message", message);
    (status, object)
}

/// The HTTP status behind an error name of another protocol.
fn status_of(name: &str) -> Option<u16> {
    Some(match name {
        "invalid_request_error" | "context_length_exceeded" => 400,
        "authentication_error" | "invalid_api_key" => 401,
        "permission_error" => 403,
        "not_found_error" | "model_not_found" => 404,
        "rate_limit_error" | "rate_limit_exceeded" | "insufficient_quota" => 429,
        "server_error" | "api_error" => 500,
        "overloaded_error" | "server_is_overloaded" => 503,
        "timeout_error" => 504,
        _ => return None,
    })
}
