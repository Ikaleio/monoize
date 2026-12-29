//! Reads content blocks, which requests and responses share.

use super::{ORIGIN, builtin_tool, citations, image, tools};
use crate::media::scope;
use crate::urp::{
    BuiltinCall, BuiltinResult, BuiltinTool, Caller, Citation, Compaction, ConfigUpdate, Executor,
    FileScope, Kind, Media, MediaUse, Medium, Node, OpaqueLevel, Reader, Reasoning, ReasoningText,
    Role, Slot, Source, Spelling, Text, ToolCall, ToolResult, ToolStatus, ToolSyntax,
    codec::media::base64,
    codec::value::{Parsed, filled, is_filled, json_text, sealed, string, token, truth},
    codec::{cache_control, opaque},
    tool_call_json::serialize_tool_call_json,
};
use serde_json::Value;

/// Reads `content` into nodes. An empty content stays in the layout.
pub(super) fn content(value: Value, owner: &Role, nodes: &mut Vec<Node>) -> Parsed<Spelling> {
    match value {
        Value::Array(blocks) if !blocks.is_empty() => {
            nodes.extend(blocks.into_iter().map(|value| block(value, owner)));
            Ok(Spelling::List)
        }
        other => filled(other).map(|text| {
            nodes.push(Node::text(owner.clone(), text));
            Spelling::Plain
        }),
    }
}

/// Reads one block of a message, a tool result or a document of the role `owner`.
pub(super) fn block(value: Value, owner: &Role) -> Node {
    let object = match value {
        Value::Object(object) => object,
        other => return opaque(ORIGIN, owner.clone(), OpaqueLevel::Part, "", other),
    };
    let name = match object.get("type") {
        Some(Value::String(name)) => name.clone(),
        _ => String::new(),
    };
    let mut reader = Reader::new(object);
    let mut id = None;
    let kind = match picture(&name, owner, &mut reader) {
        Some((known, media)) => {
            id = known;
            Some(Kind::Media(Box::new(media)))
        }
        None => kind(&name, owner, &mut reader),
    };
    let Some(kind) = kind else {
        let body = reader.into_object().map_or(Value::Null, Value::Object);
        let mut node = opaque(ORIGIN, owner.clone(), OpaqueLevel::Part, &name, body);
        if let Kind::Opaque(opaque) = &mut node.kind {
            // Tells the client which model took over.
            opaque.notice = name == "fallback";
        }
        return node;
    };
    let role = match kind {
        Kind::ToolResult(_) => Role::Tool,
        _ => owner.clone(),
    };
    let _ = reader.take_spelled("type", token);
    let cache = cache_control(&mut reader);
    let signature = match kind {
        Kind::Compaction(_) => reader.take("signature", sealed(ORIGIN)),
        _ => None,
    };
    let mut node = Node::new(role, kind).with_native(ORIGIN, reader.finish());
    node.id = id;
    node.cache = cache;
    node.signature = signature;
    node
}

/// Reads an image that a client brings back as text.
fn picture(name: &str, owner: &Role, reader: &mut Reader) -> Option<(Option<String>, Media)> {
    if name != "text" || *owner != Role::Assistant {
        return None;
    }
    let found = image::read(reader.peek("text")?.as_str()?)?;
    let _ = reader.take("text", string);
    Some(found)
}

/// `None` leaves the reader untouched.
fn kind(name: &str, owner: &Role, reader: &mut Reader) -> Option<Kind> {
    let assistant = *owner == Role::Assistant;
    let has = |key: &str| is_filled(reader.peek(key));
    let text = |key: &str| reader.peek(key).is_some_and(Value::is_string);
    Some(match name {
        "text" if text("text") => Kind::Text(Text {
            text: reader.take("text", string)?,
            citations: citation_list(reader),
            logprobs: Vec::new(),
        }),
        "image" => media(Medium::Image, reader)?,
        "document" => media(Medium::Document, reader)?,
        "thinking" if assistant && text("thinking") => Kind::Reasoning(Reasoning {
            summary: vec![ReasoningText {
                text: reader.take("thinking", string)?,
                native: None,
            }],
            sealed: reader.take("signature", sealed(ORIGIN)),
            summary_is_thinking: true,
            ..Reasoning::default()
        }),
        "redacted_thinking" if assistant && has("data") => Kind::Reasoning(Reasoning {
            sealed: reader.take("data", sealed(ORIGIN)),
            redacted: true,
            ..Reasoning::default()
        }),
        "tool_use" if assistant && has("id") && has("name") => Kind::ToolCall(ToolCall {
            call_id: reader.take("id", filled),
            name: reader.take("name", filled)?,
            namespace: reader.take("toolset_name", filled),
            syntax: ToolSyntax::Function,
            arguments: reader.take("input", arguments),
            caller: caller(reader),
            detached: false,
        }),
        "server_tool_use" if assistant && has("name") => {
            let tool = builtin_tool(&reader.take_spelled("name", token)?);
            Kind::BuiltinCall(BuiltinCall {
                search: if tool == BuiltinTool::WebSearch {
                    super::search::read_input(reader)
                } else {
                    None
                },
                tool,
                executor: Executor::Provider,
                call_id: reader.take("id", filled),
                name: None,
                server: None,
                arguments: reader.take("input", arguments),
                is_error: false,
                caller: caller(reader),
            })
        }
        "mcp_tool_use" if assistant && has("name") => Kind::BuiltinCall(BuiltinCall {
            tool: builtin_tool("mcp"),
            search: None,
            executor: Executor::Provider,
            call_id: reader.take("id", filled),
            name: reader.take("name", filled),
            server: reader.take("server_name", filled),
            arguments: reader.take("input", arguments),
            is_error: false,
            caller: None,
        }),
        "tool_result" if !assistant && has("tool_use_id") => tool_result(reader),
        "tool_reference" if *owner == Role::Tool && has("tool_name") => {
            tools::reference(reader.take("tool_name", filled)?)
        }
        "compaction" if assistant => Kind::Compaction(Compaction {
            summary: reader.take("content", string),
            sealed: reader.take("encrypted_content", sealed(ORIGIN)),
            tool_changes: reader
                .list("tool_changes", tools::read_recorded_change)
                .unwrap_or_default(),
        }),
        "tool_addition" | "tool_removal" if !assistant && *owner != Role::Tool => {
            let removal = name == "tool_removal";
            Kind::ConfigUpdate(Box::new(ConfigUpdate {
                tools: Some(reader.take_slot("tool", |tool| tools::read_change(removal, tool))?),
                ..ConfigUpdate::default()
            }))
        }
        name if assistant && name.ends_with("_tool_result") => {
            let tool = builtin_tool(name);
            let search = tool == BuiltinTool::WebSearch;
            let failed = search && super::search::failed(reader.peek("content"));
            Kind::BuiltinResult(BuiltinResult {
                tool,
                sources: if search {
                    crate::urp::codec::search::sources(reader, "content", ORIGIN)
                } else {
                    Vec::new()
                },
                executor: Executor::Provider,
                call_id: reader.take("tool_use_id", filled),
                is_error: reader.take("is_error", truth).is_some() || failed,
                caller: caller(reader),
                tools: Vec::new(),
            })
        }
        _ => return None,
    })
}

fn citation_list(reader: &mut Reader) -> Vec<Citation> {
    if !is_list(reader.peek("citations")) {
        return Vec::new();
    }
    reader
        .list("citations", |value| {
            citations::read(value).map(|citation| (citation, Slot::Typed(Spelling::Plain)))
        })
        .unwrap_or_default()
}

/// The input of a call as JSON text. Values that are on disk stay there.
fn arguments(value: Value) -> Parsed<String> {
    if crate::payload::contains_large(&value) {
        return serialize_tool_call_json(&value).map_err(|_| value);
    }
    json_text(value)
}

fn tool_result(reader: &mut Reader) -> Kind {
    let mut output = Vec::new();
    let _ = reader.take_spelled("content", |value| {
        content(value, &Role::Tool, &mut output).map(|spelling| ((), spelling))
    });
    let status = reader.take("status", filled).map(ToolStatus::from);
    let flagged = reader.take("is_error", truth).is_some();
    Kind::ToolResult(ToolResult {
        call_id: reader.take("tool_use_id", filled),
        name: None,
        namespace: reader.take("toolset_name", filled),
        syntax: ToolSyntax::Function,
        is_error: flagged || status == Some(ToolStatus::Failed),
        status,
        caller: None,
        output,
    })
}

fn caller(reader: &mut Reader) -> Option<Caller> {
    let native = reader.peek("caller")?;
    let direct = native.get("type")? == "direct";
    if !direct && !is_filled(native.get("tool_id")) {
        return None;
    }
    reader.object("caller", |caller| {
        let _ = caller.take_spelled("type", token);
        match caller.take("tool_id", filled) {
            Some(call_id) if !direct => Caller::Program { call_id },
            _ => Caller::Model,
        }
    })
}

fn media(medium: Medium, reader: &mut Reader) -> Option<Kind> {
    let (source, media_type) = reader.take_slot("source", |value| read_source(medium, value))?;
    let document = medium == Medium::Document;
    Some(Kind::Media(Box::new(Media {
        medium,
        source,
        media_type,
        filename: None,
        title: document.then(|| reader.take("title", string)).flatten(),
        context: document.then(|| reader.take("context", string)).flatten(),
        detail: None,
        purpose: MediaUse::Content,
        generated: None,
        thought: false,
    })))
}

fn read_source(medium: Medium, value: Value) -> Result<((Source, Option<String>), Slot), Value> {
    let Value::Object(object) = value else {
        return Err(value);
    };
    let mut reader = Reader::new(object);
    let Some(source) = source(medium, &mut reader) else {
        return Err(reader.into_object().map_or(Value::Null, Value::Object));
    };
    let _ = reader.take_spelled("type", token);
    let media_type = reader.take("media_type", filled);
    Ok(((source, media_type), Slot::Object(reader.finish())))
}

/// `None` leaves the reader untouched.
fn source(medium: Medium, reader: &mut Reader) -> Option<Source> {
    let document = medium == Medium::Document;
    Some(match reader.peek("type")?.as_str()? {
        "base64" => Source::Inline {
            data: reader.take_spelled("data", base64)?,
        },
        "url" => {
            let url = reader.take("url", filled)?;
            match scope::of_address(&url) {
                Some(scope) => Source::File { id: url, scope },
                None => Source::Url { url },
            }
        }
        "file" => Source::File {
            id: reader.take("file_id", filled)?,
            scope: FileScope::new(ORIGIN),
        },
        "text" if document => Source::Text {
            text: reader.take("data", string)?,
        },
        "content" if document && is_list(reader.peek("content")) => Source::Blocks {
            blocks: reader.list("content", |value| {
                Ok((block(value, &Role::User), Slot::Typed(Spelling::Plain)))
            })?,
        },
        _ => return None,
    })
}

fn is_list(value: Option<&Value>) -> bool {
    value
        .and_then(Value::as_array)
        .is_some_and(|items| !items.is_empty())
}
