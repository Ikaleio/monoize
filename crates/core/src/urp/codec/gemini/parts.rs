//! Reads the parts of a message, which requests and responses share.

use super::names::ProtoNames;
use super::{ORIGIN, builtin_tool};
use crate::media::scope::of_address;
use crate::urp::{
    BuiltinCall, BuiltinResult, BuiltinTool, Executor, Generated, Kind, Media, MediaUse, Node,
    OpaqueLevel, Reader, Reasoning, ReasoningText, Role, Slot, Source, Spelling, Text, ToolCall,
    ToolResult, ToolStatus, ToolSyntax,
    codec::media::{base64, medium_of},
    codec::opaque,
    codec::value::{Parsed, exactly, filled, is_filled, sealed, string, token, truth},
    tool_call_json::serialize_tool_call_json,
};
use serde_json::Value;

/// The members that hold the content of a part, which has exactly one of them.
const CONTENT: [&str; 9] = [
    "text",
    "inlineData",
    "fileData",
    "functionCall",
    "functionResponse",
    "executableCode",
    "codeExecutionResult",
    "toolCall",
    "toolResponse",
];

/// Media resolutions and the detail levels of the other protocols.
pub(super) const DETAILS: [(&str, &str); 3] = [
    ("low", "MEDIA_RESOLUTION_LOW"),
    ("high", "MEDIA_RESOLUTION_HIGH"),
    ("original", "MEDIA_RESOLUTION_ULTRA_HIGH"),
];

/// What an image is for. The provider marks the edited area of a mask in white.
pub(super) const REFERENCES: [(MediaUse, &str); 2] = [
    (MediaUse::EditBase, "BASE_IMAGE"),
    (MediaUse::EditMaskWhite, "MASK"),
];

/// Whether pieces of a recording can follow each other. Other formats have a header.
pub(super) fn is_raw_audio(media: &Media) -> bool {
    let media_type = media.media_type.as_deref().unwrap_or_default();
    let format = media_type.split(';').next().unwrap_or_default();
    let raw = [
        "audio/L16",
        "audio/pcm",
        "audio/basic",
        "audio/alaw",
        "audio/mulaw",
    ];
    raw.iter().any(|name| name.eq_ignore_ascii_case(format))
        && matches!(media.source, Source::Inline { .. })
        && media.filename.is_none()
        && media.detail.is_none()
        && !media.thought
}

/// Reads `parts` into nodes. An empty list stays in the layout.
pub(super) fn list(value: Value, owner: &Role, nodes: &mut Vec<Node>) -> Parsed<Spelling> {
    match value {
        Value::Array(parts) if !parts.is_empty() => {
            nodes.extend(parts.into_iter().map(|value| part(value, owner)));
            Ok(Spelling::List)
        }
        // The provider accepts a single part in place of the list.
        Value::Object(_) => {
            nodes.push(part(value, owner));
            Ok(Spelling::Plain)
        }
        other => Err(other),
    }
}

/// Reads one part of a message or a tool result of the role `owner`.
pub(super) fn part(value: Value, owner: &Role) -> Node {
    let object = match value {
        Value::Object(object) => object,
        other => return opaque(ORIGIN, owner.clone(), OpaqueLevel::Part, "", other),
    };
    let mut reader = Reader::new(object);
    let Some(mut kind) = kind(owner, &mut reader) else {
        let name = CONTENT
            .into_iter()
            .find(|name| reader.has(&reader.name(name)));
        let body = reader.into_object().map_or(Value::Null, Value::Object);
        let level = OpaqueLevel::Part;
        return opaque(ORIGIN, owner.clone(), level, name.unwrap_or_default(), body);
    };
    let mut signature = reader.take(&reader.name("thoughtSignature"), sealed(ORIGIN));
    // The provider ends an answer with its state as the signature of an empty text, and a client
    // got the state of another provider that way. Neither says anything.
    if matches!(&kind, Kind::Text(text) if text.text.is_empty())
        && !reader.has(&reader.name("audioTranscription"))
        && let Some(sealed) = &signature
        && (*owner == Role::Assistant || sealed.origin != ORIGIN)
    {
        kind = Kind::Reasoning(Reasoning::default());
    }
    if let Kind::Reasoning(reasoning) = &mut kind {
        reasoning.sealed = signature.take();
        if let Some(sealed) = &mut reasoning.sealed {
            sealed.alone |= reasoning.summary.is_empty() && sealed.origin == ORIGIN;
        }
    }
    let role = match kind {
        Kind::ToolResult(_) => Role::Tool,
        _ => owner.clone(),
    };
    let mut node = Node::new(role, kind).with_native(ORIGIN, reader.finish());
    node.signature = signature;
    node
}

/// `None` leaves the reader untouched.
fn kind(owner: &Role, reader: &mut Reader) -> Option<Kind> {
    let assistant = *owner == Role::Assistant;
    let thought = reader.peek("thought") == Some(&Value::Bool(true));
    let content = {
        let mut held = CONTENT
            .into_iter()
            .filter(|name| reader.has(&reader.name(name)));
        (held.next(), held.next())
    };
    match content {
        (Some("text"), None) if thought => assistant.then(|| thought_part(reader)).flatten(),
        (Some("text"), None) => text(reader),
        (Some(name @ ("inlineData" | "fileData")), None) => media(name, assistant, reader),
        (Some("functionCall"), None) if assistant => tool_call(reader),
        // Some histories repeat the role of the call on its reply. The part itself identifies
        // the result; leaving it opaque would make the preceding signed call look unanswered.
        (Some("functionResponse"), None) if assistant || *owner == Role::User => {
            tool_result(reader)
        }
        (Some("executableCode"), None) if assistant => executable_code(reader),
        (Some("codeExecutionResult"), None) if assistant => code_result(reader),
        (Some("toolCall"), None) if assistant => builtin_call(reader),
        (Some("toolResponse"), None) if assistant => builtin_result(reader),
        (None, None) if assistant => lone_member(thought, reader),
        _ => None,
    }
}

fn thought_part(reader: &mut Reader) -> Option<Kind> {
    let text = reader.take("text", string)?;
    let _ = reader.take("thought", truth);
    Some(thought(text))
}

fn thought(text: String) -> Kind {
    Kind::Reasoning(Reasoning {
        summary: vec![ReasoningText { text, native: None }],
        ..Reasoning::default()
    })
}

/// A part of a transcription repeats its words in a member of its own.
fn text(reader: &mut Reader) -> Option<Kind> {
    let text = reader.take("text", string)?;
    let transcription = reader.name("audioTranscription");
    let repeats = |value: &Value| value.get("text").is_some_and(|copy| copy == text.as_str());
    if reader.peek(&transcription).is_some_and(repeats) {
        reader.object(&transcription, |copy| {
            let _ = copy.take("text", exactly(&text));
        });
    }
    Some(Kind::Text(Text {
        text,
        ..Text::default()
    }))
}

/// A part without content: a signature on its own, or a transcription without words.
fn lone_member(thought: bool, reader: &mut Reader) -> Option<Kind> {
    if is_filled(reader.peek(&reader.name("thoughtSignature"))) {
        if thought {
            let _ = reader.take("thought", truth);
        }
        return Some(Kind::Reasoning(Reasoning::default()));
    }
    reader
        .has(&reader.name("audioTranscription"))
        .then(|| Kind::Text(Text::default()))
}

struct Blob {
    source: Source,
    media_type: Option<String>,
    filename: Option<String>,
}

fn media(name: &'static str, assistant: bool, reader: &mut Reader) -> Option<Kind> {
    let blob = reader.take_slot(&reader.name(name), |value| match value {
        Value::Object(object) => {
            let mut reader = Reader::new(object);
            match blob(name, &mut reader) {
                Some(blob) => Ok((blob, Slot::Object(reader.finish()))),
                None => Err(reader.into_object().map_or(Value::Null, Value::Object)),
            }
        }
        other => Err(other),
    })?;
    let Blob {
        source,
        media_type,
        filename,
    } = blob;
    Some(Kind::Media(Box::new(Media {
        medium: medium_of(media_type.as_deref().unwrap_or_default()),
        source,
        media_type,
        filename,
        title: None,
        context: None,
        detail: known_member(reader, "mediaResolution", "level", &DETAILS).map(str::to_owned),
        purpose: known_member(reader, "imageMetadata", "referenceType", &REFERENCES)
            .unwrap_or_default(),
        generated: assistant.then(Generated::default),
        thought: reader.take("thought", truth).is_some(),
    })))
}

/// Reads the member of a nested object that `names` can translate.
fn known_member<T: Copy>(
    reader: &mut Reader,
    object: &'static str,
    member: &'static str,
    names: &[(T, &str)],
) -> Option<T> {
    let object = reader.name(object);
    let value = |fields: &Value| {
        let native = fields.get(member).or_else(|| {
            let snake = super::names::snake_case(member);
            fields.get(snake.as_ref())
        });
        let known = names
            .iter()
            .find(|(_, name)| native.is_some_and(|value| value == name));
        known.map(|(typed, _)| *typed)
    };
    let typed = value(reader.peek(&object)?)?;
    reader.object(&object, |fields| {
        let _ = fields.take(&fields.name(member), filled);
    });
    Some(typed)
}

/// `None` leaves the reader untouched. Inline data without a media type cannot be told apart.
fn blob(name: &str, reader: &mut Reader) -> Option<Blob> {
    let source = if name == "inlineData" {
        if !is_filled(reader.peek(&reader.name("mimeType"))) {
            return None;
        }
        Source::Inline {
            data: reader.take_spelled("data", base64)?,
        }
    } else {
        let url = reader.take(&reader.name("fileUri"), filled)?;
        match of_address(&url) {
            Some(scope) => Source::File { id: url, scope },
            None => Source::Url { url },
        }
    };
    Some(Blob {
        source,
        media_type: reader.take(&reader.name("mimeType"), filled),
        filename: reader.take(&reader.name("displayName"), filled),
    })
}

/// An object as JSON text. Values that are on disk stay there.
fn object_text(value: Value) -> Parsed<String> {
    if !value.is_object() {
        return Err(value);
    }
    serialize_tool_call_json(&value).map_err(|_| value)
}

fn tool_call(reader: &mut Reader) -> Option<Kind> {
    let name = reader.name("functionCall");
    if !is_filled(reader.peek(&name)?.get("name")) {
        return None;
    }
    reader.object(&name, |call| {
        Kind::ToolCall(ToolCall {
            call_id: call.take("id", filled),
            name: call.take("name", filled).unwrap_or_default(),
            namespace: None,
            syntax: ToolSyntax::Function,
            arguments: call.take("args", object_text),
            caller: None,
            detached: false,
        })
    })
}

fn tool_result(reader: &mut Reader) -> Option<Kind> {
    reader.object(&reader.name("functionResponse"), |result| {
        let failed = |response: &Value| response.get("error").is_some();
        let is_error = result.peek("response").is_some_and(failed);
        let names = display_names(result);
        let text = result.take_slot("response", |response| payload(response, &names));
        let mut output: Vec<Node> = text
            .map(|text| Node::text(Role::Tool, text))
            .into_iter()
            .collect();
        let _ = result.take_spelled("parts", |value| {
            list(value, &Role::Tool, &mut output).map(|spelling| ((), spelling))
        });
        let running = result.take(&result.name("willContinue"), truth);
        Kind::ToolResult(ToolResult {
            call_id: result.take("id", filled),
            name: result.take("name", filled),
            namespace: None,
            syntax: ToolSyntax::Function,
            is_error,
            status: running.map(|_| ToolStatus::Running),
            caller: None,
            output,
        })
    })
}

/// The names of the media in a result.
fn display_names(result: &Reader) -> Vec<String> {
    let parts = result.peek("parts").and_then(Value::as_array);
    let name = |part: &Value| {
        let blob = part.get("inlineData").or_else(|| part.get("inline_data"))?;
        let name = blob.get("displayName").or_else(|| blob.get("display_name"));
        name?.as_str().map(str::to_owned)
    };
    parts.into_iter().flatten().filter_map(name).collect()
}

/// Reads the payload of a result as text. The words of a failure stand on their own, and so do
/// those of a result that otherwise only points at its media. Any other payload is JSON text.
fn payload(response: Value, names: &[String]) -> Parsed<(String, Slot)> {
    let Value::Object(object) = &response else {
        return Err(response);
    };
    let is_link = |link: &Value| {
        let name = link.get("$ref").and_then(Value::as_str);
        name.is_some_and(|name| names.iter().any(|known| known == name))
    };
    let links = object.iter().filter(|(key, value)| match key.as_str() {
        "attachment" => is_link(value),
        "attachments" => value
            .as_array()
            .is_some_and(|links| links.iter().all(is_link)),
        _ => false,
    });
    let links = links.count();
    let has = |key: &str| object.get(key).is_some_and(Value::is_string);
    let words = match (object.len() - links, links) {
        (1, _) if has("error") => "error",
        (1, 1..) if has("output") => "output",
        _ => return object_text(response).map(|text| (text, Slot::Typed(Spelling::Plain))),
    };
    let Value::Object(object) = response else {
        return Err(response);
    };
    let mut reader = Reader::new(object);
    let text = reader.take(words, string).unwrap_or_default();
    Ok((text, Slot::Object(reader.finish())))
}

/// The code has no meaning for another protocol and stays in the layout.
fn executable_code(reader: &mut Reader) -> Option<Kind> {
    reader.object(&reader.name("executableCode"), |code| {
        Kind::BuiltinCall(BuiltinCall {
            tool: BuiltinTool::CodeExecution,
            search: None,
            executor: Executor::Provider,
            call_id: code.take("id", filled),
            name: None,
            server: None,
            arguments: None,
            is_error: false,
            caller: None,
        })
    })
}

/// Whether an outcome of executed code is a failure.
pub(super) fn is_failure(outcome: &str) -> bool {
    !matches!(outcome, "OUTCOME_OK" | "OUTCOME_UNSPECIFIED")
}

fn code_result(reader: &mut Reader) -> Option<Kind> {
    reader.object(&reader.name("codeExecutionResult"), |result| {
        let outcome = result.take_spelled("outcome", token);
        Kind::BuiltinResult(BuiltinResult {
            tool: BuiltinTool::CodeExecution,
            sources: Vec::new(),
            executor: Executor::Provider,
            call_id: result.take("id", filled),
            is_error: outcome.is_some_and(|outcome| is_failure(&outcome)),
            caller: None,
            tools: Vec::new(),
        })
    })
}

fn builtin_call(reader: &mut Reader) -> Option<Kind> {
    let name = reader.name("toolCall");
    tool_type(reader.peek(&name)?)?;
    reader.object(&name, |call| {
        Kind::BuiltinCall(BuiltinCall {
            tool: take_tool_type(call),
            search: None,
            executor: Executor::Provider,
            call_id: call.take("id", filled),
            name: None,
            server: None,
            arguments: call.take("args", object_text),
            is_error: false,
            caller: None,
        })
    })
}

fn builtin_result(reader: &mut Reader) -> Option<Kind> {
    let name = reader.name("toolResponse");
    tool_type(reader.peek(&name)?)?;
    reader.object(&name, |result| {
        Kind::BuiltinResult(BuiltinResult {
            tool: take_tool_type(result),
            sources: Vec::new(),
            executor: Executor::Provider,
            call_id: result.take("id", filled),
            is_error: false,
            caller: None,
            tools: Vec::new(),
        })
    })
}

fn tool_type(call: &Value) -> Option<&str> {
    let native = call.get("toolType").or_else(|| call.get("tool_type"))?;
    native.as_str().filter(|name| !name.is_empty())
}

fn take_tool_type(call: &mut Reader) -> BuiltinTool {
    let native = call.take_spelled(&call.name("toolType"), token);
    builtin_tool(&native.unwrap_or_default())
}
