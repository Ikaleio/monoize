//! Reads a request.

use super::items::{self, Side};
use super::{ORIGIN, is_list, parts, tools, type_of};
use crate::urp::{
    Compact, LogprobConfig, Message, Native, Node, PersistentReasoning, Place, Reader, Request,
    Role, Slot, Spelling, Transcript,
    codec::Malformed,
    codec::openai::{reasoning_config, shared_controls, tier},
    codec::value::{boolean, exactly, filled, object, small, unsigned},
};
use serde_json::Value;

pub(super) const ENCRYPTED: &str = "reasoning.encrypted_content";
pub(super) const LOGPROBS: &str = "message.output_text.logprobs";
/// The first name of `reasoning.summary`.
pub(super) const OLD_SUMMARY: &str = "generate_summary";
/// The last item of an input that asks for a summary instead of an answer.
pub(super) const TRIGGER: &str = "compaction_trigger";

pub fn decode_request(body: Value) -> Result<Request, Malformed> {
    let Value::Object(body) = body else {
        return Err(Malformed::new("responses request must be object"));
    };
    let mut reader = Reader::new(body);
    let model = reader.take("model", filled).ok_or_else(|| {
        Malformed::new(match reader.peek("prompt") {
            // The gateway routes by the model, and cannot look into a stored prompt.
            Some(_) => "missing model: a stored prompt needs an explicit model",
            None => "missing model",
        })
    })?;
    let mut request = Request {
        model,
        max_output_tokens: reader.take("max_output_tokens", unsigned),
        background: reader.take("background", boolean),
        ..Request::default()
    };
    shared_controls(&mut reader, &mut request);
    request.service.tier = tier(ORIGIN, &mut reader);
    instructions(&mut reader, &mut request.input);
    input(&mut reader, &mut request)?;
    history(&mut reader, &mut request);
    request.tools = tools::read_all(&mut reader, "tools");
    request.tool_choice = tools::read_choice(&mut reader);
    request.reasoning = reader.object("reasoning", |reader| {
        let mut config = reasoning_config(reader);
        if config.summary.is_none() {
            config.summary = reader.take(OLD_SUMMARY, filled);
        }
        config
    });
    if is_persistent_turn(&reader) {
        let config = request.reasoning.get_or_insert_default();
        config.persistent.get_or_insert(PersistentReasoning::Client);
    }
    include(&mut reader, &mut request);
    reader.group("text", |text| {
        request.response_format = tools::read_format(text);
        request.verbosity = text.take("verbosity", filled);
    });
    request.session = reader
        .group("client_metadata", |client| {
            client.take("session_id", filled)
        })
        .flatten();
    if request.compaction.is_none() {
        request.compaction = compaction(&mut reader);
    }
    request.native = Some(Native::new(ORIGIN, reader.finish()));
    Ok(request)
}

/// Whether Codex keeps the clock of this turn, which only the metadata of the turn tells.
fn is_persistent_turn(reader: &Reader) -> bool {
    let turn = reader
        .peek("client_metadata")
        .and_then(|metadata| metadata.get("x-codex-turn-metadata")?.as_str())
        .and_then(|turn| serde_json::from_str::<Value>(turn).ok());
    turn.is_some_and(|turn| turn["reasoning_effort"] == "persistent")
}

/// Reads a string, or a list of parts and messages.
fn instructions(reader: &mut Reader, transcript: &mut Transcript) {
    let mut loose = Vec::new();
    let _ = reader.take_spelled("instructions", |value| {
        let list = match value {
            Value::Array(list) if !list.is_empty() => list,
            other => {
                loose.push(Node::text(Role::System, filled(other)?));
                return Ok(((), Spelling::Plain));
            }
        };
        for value in list {
            let item = value
                .as_object()
                .is_some_and(|object| object.contains_key("role") || type_of(object) == "message");
            if !item {
                loose.push(parts::read(value, &Role::System));
                continue;
            }
            close_loose(&mut loose, transcript);
            if let items::Item::Message(message, nodes) = items::read(value, Side::Input) {
                let place = Place::Instructions;
                items::push_message(Message { place, ..*message }, nodes, transcript);
            }
        }
        Ok(((), Spelling::List))
    });
    close_loose(&mut loose, transcript);
}

fn close_loose(loose: &mut Vec<Node>, transcript: &mut Transcript) {
    if !loose.is_empty() {
        let message = Message {
            place: Place::Instructions,
            ..Message::default()
        };
        items::push_message(message, std::mem::take(loose), transcript);
    }
}

fn input(reader: &mut Reader, request: &mut Request) -> Result<(), Malformed> {
    if matches!(
        reader.peek("input"),
        Some(Value::Bool(_) | Value::Number(_))
    ) {
        return Err(Malformed::new("input must be a string or a list of items"));
    }
    let transcript = &mut request.input;
    let compaction = &mut request.compaction;
    let _ = reader.take_spelled("input", |value| {
        let mut list = match value {
            Value::Array(list) if !list.is_empty() => list,
            Value::Object(item) => vec![Value::Object(item)],
            other => {
                transcript
                    .nodes
                    .push(Node::text(Role::User, filled(other)?));
                return Ok(((), Spelling::Plain));
            }
        };
        let trigger = |item: &Value| {
            item.as_object()
                .is_some_and(|item| item.len() == 1 && type_of(item) == TRIGGER)
        };
        if list.pop_if(|last| trigger(last)).is_some() {
            *compaction = Some(Compact::Now { instructions: None });
        }
        for item in list {
            items::push(item, Side::Input, transcript);
        }
        Ok(((), Spelling::List))
    });
    Ok(())
}

fn history(reader: &mut Reader, request: &mut Request) {
    let history = &mut request.history;
    history.previous_id = reader.take("previous_response_id", filled);
    history.prompt = reader.take("prompt", object);
    history.conversation = reader.take_slot("conversation", |value| {
        let Value::Object(object) = value else {
            return filled(value).map(|id| (id, Slot::Typed(Spelling::Plain)));
        };
        let mut conversation = Reader::new(object);
        match conversation.take("id", filled) {
            Some(id) => Ok((id, Slot::Object(conversation.finish()))),
            None => Err(conversation
                .into_object()
                .map_or(Value::Null, Value::Object)),
        }
    });
}

/// `include` lists what else the client wants to receive.
fn include(reader: &mut Reader, request: &mut Request) {
    let mut encrypted = false;
    let mut enabled = false;
    if is_list(reader.peek("include")) {
        reader.list("include", |value| {
            match value.as_str() {
                Some(ENCRYPTED) => encrypted = true,
                Some(LOGPROBS) => enabled = true,
                _ => return Err(value),
            }
            let name = filled(value)?;
            Ok(((), Slot::Typed(Spelling::Token(name))))
        });
    }
    if encrypted {
        request.reasoning.get_or_insert_default().encrypted = Some(true);
    }
    let top = reader.take("top_logprobs", small);
    if enabled || top.is_some() {
        request.logprobs = Some(LogprobConfig {
            enabled: enabled.then_some(true),
            top,
        });
    }
}

fn compaction(reader: &mut Reader) -> Option<Compact> {
    let mut seen = false;
    let edits = reader.list("context_management", |edit| {
        let readable = edit.get("type").is_some_and(|kind| kind == "compaction")
            && edit
                .get("compact_threshold")
                .is_none_or(|threshold| threshold.is_u64() || threshold.is_null());
        match edit {
            Value::Object(edit) if readable && !std::mem::replace(&mut seen, true) => {
                let mut edit = Reader::new(edit);
                let _ = edit.take("type", exactly("compaction"));
                let input_tokens = edit.take("compact_threshold", unsigned);
                Ok((Compact::At { input_tokens }, Slot::Object(edit.finish())))
            }
            other => Err(other),
        }
    });
    edits?.pop()
}
