//! Writes parts, which requests and responses share.

use super::names::{ProtoNames, fill};
use super::parts::{DETAILS, REFERENCES, is_failure};
use super::{ORIGIN, builtin_tool, unsupported};
use crate::media::bytes::{essence, infer_mime, is_text};
use crate::payload;
use crate::urp::{
    BuiltinCall, BuiltinResult, BuiltinTool, Compaction, Kind, Layout, Losses, Media, MediaUse,
    Node, Owner, Reasoning, ReasoningText, Role, Sealed, Source, Text, ToolCall, ToolResult,
    ToolStatus, ToolSyntax, Unsupported,
    codec::media::write_base64,
    codec::value::{Object, Put},
    codec::{seal, write_opaque},
    tool_call_json::{integerize_json_floats, parse_tool_call_json},
};
use serde_json::{Map, Value, json};
use xxhash_rust::xxh3::xxh3_64;

/// Who gets the part.
#[derive(Debug, Clone, Copy)]
pub(super) enum Receiver<'a> {
    /// `resolution` tells whether the model accepts one for each part.
    Provider { resolution: bool },
    /// A client, see [`Client::issuer`](crate::urp::codec::Client).
    Client { issuer: Option<&'a str> },
}

impl Receiver<'_> {
    /// Sealed state as the receiver gets it. The provider can only read its own.
    pub fn seal(self, sealed: Sealed, losses: &mut Losses) -> Option<String> {
        let written = match self {
            Self::Client { issuer } => seal::close(sealed, ORIGIN, issuer),
            Self::Provider { .. } => (sealed.origin == ORIGIN).then_some(sealed.value),
        };
        if written.is_none() {
            losses.add(Owner::Node, None, "signature");
        }
        written
    }
}

/// `None` when the node has no place in the protocol, which is then listed.
pub(super) fn part(
    mut node: Node,
    receiver: Receiver<'_>,
    losses: &mut Losses,
) -> Result<Option<Value>, Unsupported> {
    let native = node.layout(ORIGIN).is_some();
    let layout = node.take_layout(ORIGIN);
    let Node {
        id: _,
        msg: _,
        role: _,
        agent,
        // The request encoder already listed it.
        cache: _,
        signature,
        kind,
        native: _,
    } = node;
    if agent.is_some() {
        losses.add(Owner::Node, None, "agent");
        // What a subagent says is not part of the answer.
        if matches!(receiver, Receiver::Client { .. }) {
            return Ok(None);
        }
    }
    let mut object = match kind {
        // The provider rejects an empty part.
        Kind::Text(text) if !native && signature.is_none() && text.text.is_empty() => {
            return Ok(None);
        }
        Kind::Text(text) => text_part(text, native, &layout, losses),
        Kind::Refusal(refusal) => words(refusal.text, false),
        Kind::Media(media) => media_part(*media, native, receiver, &layout, losses)?,
        Kind::Reasoning(reasoning) => {
            match thought_part(reasoning, native, receiver, &layout, losses) {
                Some(object) => object,
                None => return Ok(None),
            }
        }
        Kind::ToolCall(call) => tool_call(call, native, losses)?,
        Kind::ToolResult(result) => {
            tool_result(result, native.then_some(&layout), receiver, losses)?
        }
        Kind::BuiltinCall(call) if native => builtin_call(call, &layout)?,
        Kind::BuiltinResult(result) if native => builtin_result(result, &layout),
        Kind::BuiltinCall(BuiltinCall { tool, .. })
        | Kind::BuiltinResult(BuiltinResult { tool, .. }) => {
            let asked = matches!(receiver, Receiver::Provider { .. });
            if asked && tool != BuiltinTool::WebSearch {
                return Err(unsupported("a call of a provider tool"));
            }
            losses.add(Owner::Node, None, tool.as_str());
            return Ok(None);
        }
        Kind::Compaction(Compaction {
            summary: Some(summary),
            sealed: _,
            tool_changes: _,
        }) => words(summary, false),
        Kind::Compaction(_) if matches!(receiver, Receiver::Client { .. }) => {
            losses.add(Owner::Node, None, "compaction");
            return Ok(None);
        }
        Kind::Compaction(_) => return Err(unsupported("an encrypted summary")),
        Kind::ConfigUpdate(_) => return Err(unsupported("a change of tools in between")),
        Kind::Empty => return Ok(None),
        Kind::Opaque(opaque) if opaque.origin == ORIGIN => {
            return Ok(Some(write_opaque(opaque, None)));
        }
        Kind::Opaque(opaque) if opaque.notice => {
            losses.add(Owner::Node, Some(opaque.origin), opaque.name);
            return Ok(None);
        }
        Kind::Opaque(_) => return Err(unsupported("a native item of another protocol")),
    };
    let signature = signature.and_then(|sealed| receiver.seal(sealed, losses));
    object.put_some("thoughtSignature", signature);
    Ok(Some(Value::Object(fill(layout, object))))
}

/// A part with text, which is a fragment when the answer is a stream.
pub(super) fn words(text: String, thought: bool) -> Object {
    let mut object = Map::new();
    object.put("text", text);
    if thought {
        object.put("thought", true);
    }
    object
}

fn text_part(text: Text, native: bool, layout: &Layout, losses: &mut Losses) -> Object {
    let Text {
        text,
        citations,
        // Scores have no meaning in a history. A response writes them next to its content.
        logprobs: _,
    } = text;
    if !citations.is_empty() {
        losses.add(Owner::Node, None, "citations");
    }
    let mut object = Map::new();
    let copy = layout.nested(&layout.name("audioTranscription"));
    if copy.is_some_and(|copy| copy.is_typed("text")) {
        object.put("audioTranscription", json!({"text": text.as_str()}));
    }
    if !native || layout.is_typed("text") || !text.is_empty() {
        object.put("text", text);
    }
    object
}

/// The provider separates the paragraphs of a thought with an empty line.
fn joined(parts: Vec<ReasoningText>) -> Option<String> {
    parts
        .into_iter()
        .map(|part| part.text)
        .reduce(|mut text, more| {
            if !text.is_empty() && !more.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str(&more);
            text
        })
}

/// The words of a thought that a client or the provider gets to see.
pub(super) fn shown(text: Vec<ReasoningText>, summary: Vec<ReasoningText>) -> Option<String> {
    let raw = joined(text).filter(|text| !text.is_empty());
    raw.or_else(|| joined(summary))
}

fn thought_part(
    reasoning: Reasoning,
    native: bool,
    receiver: Receiver<'_>,
    layout: &Layout,
    losses: &mut Losses,
) -> Option<Object> {
    let Reasoning {
        text,
        summary,
        sealed,
        logprobs: _,
        redacted: _,
        summary_is_thinking: _,
        continues: _,
    } = reasoning;
    let shown = shown(text, summary);
    let sealed = sealed.and_then(|sealed| receiver.seal(sealed, losses));
    let mut object = Map::new();
    if native {
        let silent = || layout.is_typed("text").then(String::new);
        object.put_some("text", shown.or_else(silent));
        if layout.is_typed("thought") {
            object.put("thought", true);
        }
    } else {
        let shown = shown.unwrap_or_default();
        let silent = shown.is_empty();
        if silent && sealed.is_none() {
            return None;
        }
        // Clients drop thoughts from their history. An empty text brings the state back.
        object = words(shown, !silent);
    }
    object.put_some("thoughtSignature", sealed);
    Some(object)
}

/// Office formats, which the provider only opens by their address.
const OFFICE: [&str; 4] = [
    "application/msword",
    "application/vnd.ms-",
    "application/vnd.openxmlformats-",
    "application/vnd.oasis.",
];

/// Whether the provider reads files of this type.
fn is_accepted(media_type: &str, inline: bool) -> bool {
    let name = essence(media_type);
    match name.split_once('/') {
        Some(("audio" | "video", _)) => true,
        Some(("image", format)) => matches!(
            format,
            "png" | "jpeg" | "jpg" | "webp" | "heic" | "heif" | "gif" | "avif"
        ),
        _ => {
            matches!(&*name, "application/pdf" | "application/rtf")
                || is_text(media_type)
                || (!inline && OFFICE.iter().any(|prefix| name.starts_with(prefix)))
        }
    }
}

fn media_part(
    media: Media,
    native: bool,
    receiver: Receiver<'_>,
    layout: &Layout,
    losses: &mut Losses,
) -> Result<Object, Unsupported> {
    let Media {
        medium: _,
        source,
        mut media_type,
        filename,
        title,
        // The caller writes it in front of the document.
        context: _,
        detail,
        purpose,
        // Tells how the media was made, which a part cannot say.
        generated: _,
        thought,
    } = media;
    if !native && matches!(receiver, Receiver::Provider { .. }) {
        let mut inline = false;
        if let Source::Inline { data } = &source {
            inline = true;
            let shown = || infer_mime(data, filename.as_deref()).map(str::to_owned);
            media_type = media_type.or_else(shown);
        }
        match &media_type {
            Some(name) if !is_accepted(name, inline) => {
                return Err(unsupported("a file of this type"));
            }
            None if inline => return Err(unsupported("a file of an unknown type")),
            _ => {}
        }
    }
    let mut data = Map::new();
    data.put_some("mimeType", media_type);
    let key = match source {
        Source::Inline { data: bytes } => {
            let spelling = layout
                .nested(&layout.name("inlineData"))
                .and_then(|blob| blob.spelling("data"));
            data.put("data", write_base64(bytes, spelling));
            "inlineData"
        }
        Source::Url { url } => {
            data.put("fileUri", url);
            "fileData"
        }
        Source::File { id, scope } if scope.protocol == ORIGIN => {
            data.put("fileUri", id);
            "fileData"
        }
        Source::File { .. } => return Err(unsupported("a file stored at another provider")),
        Source::Text { .. } | Source::Blocks { .. } => {
            return Err(unsupported("a document inside of a tool result"));
        }
    };
    data.put_some("displayName", filename.or(title));
    let mut object = Map::new();
    object.put(key, data);
    write_detail(detail, native, receiver, &mut object, losses);
    write_purpose(purpose, receiver, &mut object)?;
    if thought {
        object.put("thought", true);
    }
    Ok(object)
}

fn write_detail(
    detail: Option<String>,
    native: bool,
    receiver: Receiver<'_>,
    object: &mut Object,
    losses: &mut Losses,
) {
    let Some(detail) = detail.filter(|detail| detail != "auto") else {
        return;
    };
    let accepted = native || matches!(receiver, Receiver::Provider { resolution: true });
    match DETAILS.iter().find(|(known, _)| *known == detail) {
        Some((_, level)) if accepted => object.put("mediaResolution", json!({"level": level})),
        _ => losses.add(Owner::Node, None, "detail"),
    }
}

fn write_purpose(
    purpose: MediaUse,
    receiver: Receiver<'_>,
    object: &mut Object,
) -> Result<(), Unsupported> {
    if let Some((_, reference)) = REFERENCES.iter().find(|(known, _)| *known == purpose) {
        object.put("imageMetadata", json!({"referenceType": reference}));
        return Ok(());
    }
    // As a plain picture it would become a part of the scene.
    let edits = matches!(purpose, MediaUse::EditMask | MediaUse::EditMarkup);
    match edits && matches!(receiver, Receiver::Provider { .. }) {
        true => Err(unsupported("an edit with this kind of mask")),
        false => Ok(()),
    }
}

/// The arguments of a call as an object. Some Chat providers send an empty text for a call without
/// arguments.
fn arguments(text: Option<String>, native: bool) -> Result<Option<Value>, Unsupported> {
    let text = match text {
        None if native => return Ok(None),
        text => text.filter(|text| !text.trim().is_empty()),
    };
    let mut arguments = match text {
        Some(text) => parse_tool_call_json(&text).ok().filter(Value::is_object),
        None => Some(json!({})),
    }
    .ok_or_else(|| unsupported("a tool call with incomplete arguments"))?;
    if !native {
        integerize_json_floats(&mut arguments);
    }
    Ok(Some(arguments))
}

fn tool_call(call: ToolCall, native: bool, losses: &mut Losses) -> Result<Object, Unsupported> {
    let ToolCall {
        call_id,
        name,
        namespace,
        syntax,
        arguments: text,
        // The provider has no other kind of caller.
        caller: _,
        // The declaration of the function already says so.
        detached: _,
    } = call;
    if syntax == ToolSyntax::Custom {
        return Err(unsupported("a tool call with free text"));
    }
    if namespace.is_some() {
        losses.add(Owner::Node, None, "namespace");
    }
    let mut call = Map::new();
    call.put_some("id", call_id);
    call.put("name", name);
    call.put_some("args", arguments(text, native)?);
    Ok(single("functionCall", call))
}

fn single(key: &str, value: Object) -> Object {
    let mut object = Map::new();
    object.put(key, value);
    object
}

/// `layout` is how the part arrived, when it is one of this protocol.
fn tool_result(
    result: ToolResult,
    layout: Option<&Layout>,
    receiver: Receiver<'_>,
    losses: &mut Losses,
) -> Result<Object, Unsupported> {
    let native = layout.is_some();
    let ToolResult {
        call_id,
        name,
        namespace: _,
        syntax,
        is_error,
        status,
        caller: _,
        output,
    } = result;
    if syntax == ToolSyntax::Custom {
        return Err(unsupported("a tool call with free text"));
    }
    if !native && status == Some(ToolStatus::Running) {
        return Err(unsupported("a tool that still runs"));
    }
    let mut text: Option<String> = None;
    let mut media = Vec::new();
    let output = output.into_iter().flat_map(|node| match node.kind {
        Kind::Media(media) if !native => expand(*media, node.role, None),
        kind => vec![Node { kind, ..node }],
    });
    for mut node in output {
        match &mut node.kind {
            Kind::Text(more) => match &mut text {
                Some(text) => text.push_str(&more.text),
                None => text = Some(std::mem::take(&mut more.text)),
            },
            Kind::Media(more) if !native && !matches!(more.source, Source::Inline { .. }) => {
                return Err(unsupported("a file address in a tool result"));
            }
            _ => media.extend(part(node, receiver, losses)?),
        }
    }
    let words = layout.and_then(|layout| {
        let result = layout.nested(&layout.name("functionResponse"))?;
        let response = result.nested("response")?;
        ["output", "error"]
            .into_iter()
            .find(|key| response.is_typed(key))
    });
    let mut response = match (text, words) {
        (None, _) if native => None,
        (Some(text), Some(words)) => Some(Map::from_iter([(words.to_owned(), text.into())])),
        (text, _) => Some(payload_of(text.unwrap_or_default(), is_error, native)),
    };
    if let Some(response) = response.as_mut().filter(|_| !native) {
        attach(call_id.as_deref(), &mut media, response);
    }
    let mut object = Map::new();
    object.put_some("id", call_id);
    object.put_some("name", name);
    object.put_some("response", response);
    if !media.is_empty() {
        object.put("parts", media);
    }
    if status == Some(ToolStatus::Running) {
        object.put("willContinue", true);
    }
    Ok(single("functionResponse", object))
}

/// Writes out a document that holds text or blocks, because the provider only takes files. Its
/// title and context go in front.
pub(super) fn expand(mut media: Media, role: Role, signature: Option<Sealed>) -> Vec<Node> {
    let written = matches!(media.source, Source::Text { .. } | Source::Blocks { .. });
    let title = media.title.take_if(|_| written || media.filename.is_some());
    let about: Vec<String> = title.into_iter().chain(media.context.take()).collect();
    let mut nodes = Vec::new();
    if !about.is_empty() {
        nodes.push(Node::text(role.clone(), about.join("\n") + "\n"));
    }
    match media.source {
        Source::Text { text } => nodes.push(Node::text(role, text)),
        Source::Blocks { blocks } => nodes.extend(blocks),
        _ => {
            let mut node = Node::new(role, Kind::Media(Box::new(media)));
            node.signature = signature;
            nodes.push(node);
        }
    }
    nodes
}

/// The payload of a result. The provider reads `output` as a result and `error` as a failure. A
/// tool that returns an object of its own keeps it, as long as it cannot be mistaken for the other.
fn payload_of(text: String, is_error: bool, native: bool) -> Object {
    let wrap = |key: &str, value: Value| Map::from_iter([(key.to_owned(), value)]);
    let is_object = text.trim_start().starts_with('{') || payload::has_large_text(&text);
    let object = match is_object.then(|| parse_tool_call_json(&text)) {
        Some(Ok(Value::Object(object))) => object,
        _ => {
            let key = if is_error { "error" } else { "output" };
            return wrap(key, text.into());
        }
    };
    match (is_error, object.contains_key("error")) {
        _ if native => object,
        (true, false) => wrap("error", object.into()),
        (false, true) => wrap("output", object.into()),
        _ => object,
    }
}

/// Names the media of a result, and points at them from its payload. The names are a part of the
/// prompt, so they depend on nothing but the call.
fn attach(call_id: Option<&str>, media: &mut [Value], response: &mut Object) {
    let call = xxh3_64(call_id.unwrap_or_default().as_bytes());
    let mut names: Vec<String> = Vec::new();
    for part in media.iter_mut() {
        let Some(Value::Object(blob)) = part.get_mut("inlineData") else {
            continue;
        };
        let own = blob.get("displayName").and_then(Value::as_str);
        let own = own.filter(|own| !names.iter().any(|name| name == own));
        let name = match own {
            Some(own) => own.to_owned(),
            None => format!("attachment-{call:016x}-{}", names.len()),
        };
        blob.put("displayName", name.as_str());
        names.push(name);
    }
    let mut links: Vec<Value> = names.iter().map(|name| json!({"$ref": name})).collect();
    let (key, value) = match links.len() {
        0 => return,
        1 => ("attachment", links.remove(0)),
        _ => ("attachments", Value::Array(links)),
    };
    if response.contains_key(key) {
        let payload = std::mem::take(response);
        response.put("output", payload);
    }
    response.put(key, value);
}

fn builtin_call(call: BuiltinCall, layout: &Layout) -> Result<Object, Unsupported> {
    let BuiltinCall {
        tool,
        search: _,
        executor: _,
        call_id,
        // Members that a tool of this provider does not have.
        name: _,
        server: _,
        arguments: text,
        is_error: _,
        caller: _,
    } = call;
    let mut object = Map::new();
    object.put_some("id", call_id);
    if tool == BuiltinTool::CodeExecution && layout.has(&layout.name("executableCode")) {
        return Ok(single("executableCode", object));
    }
    object.put("toolType", tool_type(&tool, "toolCall", layout));
    object.put_some("args", arguments(text, true)?);
    Ok(single("toolCall", object))
}

fn tool_type<'a>(tool: &'a BuiltinTool, member: &'static str, layout: &'a Layout) -> &'a str {
    let native = layout
        .nested(&layout.name(member))
        .and_then(|call| call.token(&call.name("toolType"), |name| builtin_tool(name) == *tool));
    native.unwrap_or(tool.as_str())
}

fn builtin_result(result: BuiltinResult, layout: &Layout) -> Object {
    let BuiltinResult {
        tool,
        sources: _,
        executor: _,
        call_id,
        is_error,
        caller: _,
        tools: _,
    } = result;
    let mut object = Map::new();
    object.put_some("id", call_id);
    let code = layout.nested(&layout.name("codeExecutionResult"));
    if let Some(code) = code.filter(|_| tool == BuiltinTool::CodeExecution) {
        let outcome = code.token("outcome", |outcome| is_failure(outcome) == is_error);
        if code.is_typed("outcome") || is_error {
            let default = if is_error {
                "OUTCOME_FAILED"
            } else {
                "OUTCOME_OK"
            };
            object.put("outcome", outcome.unwrap_or(default));
        }
        return single("codeExecutionResult", object);
    }
    object.put("toolType", tool_type(&tool, "toolResponse", layout));
    single("toolResponse", object)
}
