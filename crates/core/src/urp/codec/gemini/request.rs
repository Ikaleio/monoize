//! Reads a request.

use super::names::ProtoNames;
use super::{ORIGIN, generation, parts, tools};
use crate::urp::{
    Kind, Message, Native, Place, Reader, Request, Role, Spelling, Tier, Transcript,
    codec::Malformed,
    codec::value::{Parsed, boolean, filled, token},
};
use serde_json::{Map, Value};

/// The model is part of the URL. A client may repeat it in the body, also as `models/<name>`.
pub(super) const MODEL_PREFIX: &str = "models/";

pub fn decode_request(body: Value) -> Result<Request, Malformed> {
    let Value::Object(body) = body else {
        return Err(Malformed::new("Gemini request must be an object"));
    };
    let mut reader = Reader::new(body);
    let mut request = Request {
        model: reader.take_spelled("model", model).unwrap_or_default(),
        input: conversation(&mut reader)?,
        tools: tools::list(&mut reader),
        tool_choice: tools::read_choice(&mut reader),
        ..Request::default()
    };
    generation::read(&mut reader, &mut request);
    let history = &mut request.history;
    history.cached_content = reader.take(&reader.name("cachedContent"), filled);
    history.continuation = reader.take(&reader.name("continuationToken"), filled);
    history.store = reader.take("store", boolean);
    request.service.tier = reader.take_spelled(&reader.name("serviceTier"), |value| {
        token(value).map(|(name, spelling)| (Tier::read(ORIGIN, &name), spelling))
    });
    request.safety_identifier = reader
        .group("labels", |labels| labels.take("safety_identifier", filled))
        .flatten();
    request.native = Some(Native::new(ORIGIN, reader.finish()));
    Ok(request)
}

fn model(value: Value) -> Parsed<(String, Spelling)> {
    filled(value).map(|name| match name.strip_prefix(MODEL_PREFIX) {
        Some(bare) => (bare.to_owned(), Spelling::Token(name)),
        None => (name, Spelling::Plain),
    })
}

fn conversation(reader: &mut Reader) -> Result<Transcript, Malformed> {
    let mut transcript = Transcript::default();
    let _ = reader.take(&reader.name("systemInstruction"), |value| match value {
        Value::Object(object) => {
            read_message(
                object,
                Place::Instructions,
                Some(Role::System),
                &mut transcript,
            );
            Ok(())
        }
        other => Err(other),
    });
    if !reader.has("contents") {
        return Ok(transcript);
    }
    let contents = reader.take("contents", |value| match value {
        Value::Array(contents) => Ok(contents),
        other => Err(other),
    });
    for value in contents.ok_or_else(|| Malformed::new("contents must be an array"))? {
        let Value::Object(object) = value else {
            return Err(Malformed::new("contents: each entry must be an object"));
        };
        read_message(object, Place::Conversation, None, &mut transcript);
    }
    Ok(transcript)
}

/// The author that a native role names. A content without a role comes from the user.
pub(super) fn role(name: &str) -> Role {
    match name {
        "model" => Role::Assistant,
        "user" | "function" => Role::User,
        name => Role::from(name.to_owned()),
    }
}

/// Reads a content object into a message. `owner` is the author that its place implies.
pub(super) fn read_message(
    object: Map<String, Value>,
    place: Place,
    owner: Option<Role>,
    transcript: &mut Transcript,
) {
    let mut reader = Reader::new(object);
    let named = reader.take_spelled("role", |value| match value.as_str().map(role) {
        Some(named) if owner.as_ref().is_none_or(|owner| named == *owner) => {
            token(value).map(|(_, spelling)| (named, spelling))
        }
        _ => Err(value),
    });
    let history = owner.is_none();
    let owner = owner.or(named).unwrap_or(Role::User);
    let mut nodes = Vec::new();
    let _ = reader.take_spelled("parts", |value| {
        parts::list(value, &owner, &mut nodes).map(|spelling| ((), spelling))
    });
    if history && owner == Role::Assistant {
        // A client may move a thought's trailing signature onto the next call. Actual Gemini
        // signatures belong to that call; foreign reasoning state belongs to the thought.
        let mut parts = nodes.iter_mut().peekable();
        while let Some(node) = parts.next() {
            if let Kind::Reasoning(thought) = &mut node.kind
                && thought.sealed.is_none()
                && let Some(next) = parts.peek_mut()
                && matches!(next.kind, Kind::ToolCall(_))
            {
                thought.sealed = next.signature.take_if(|sealed| sealed.origin != ORIGIN);
            }
        }
    }
    let message = Message {
        place,
        native: Some(Native::new(ORIGIN, reader.finish())),
        ..Message::default()
    };
    let id = transcript.add(message, nodes);
    transcript.close(id, owner);
}
