//! Reads items, which the input of a request and the output of a response share.

use super::tools::read_update;
use super::{ORIGIN, builtin_tool, is_list, media, opaque, parts, type_of};
use crate::urp::{
    BuiltinCall, BuiltinResult, BuiltinTool, Caller, Compaction, Executor, Kind, Message, Native,
    Node, OpaqueLevel, Phase, Place, Reader, Reasoning, ReasoningText, Role, Slot, Spelling,
    ToolCall, ToolResult, ToolStatus, ToolSyntax, Transcript,
    codec::openai::cache_breakpoint,
    codec::value::{Object, Parsed, exactly, filled, is_filled, sealed, string, token, truth},
    tool_call_json::serialize_tool_call_json,
};
use serde_json::Value;

/// The list that holds an item. It decides what an item means that does not say it itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Side {
    Input,
    Output,
}

#[derive(Debug, Clone)]
pub(super) enum Item {
    Message(Box<Message>, Vec<Node>),
    Node(Box<Node>),
}

/// Input or output items as a conversation. Each item is read on its own, so a cut between two of
/// them does not matter: `read_items(a ++ b)` equals `read_items(a)` with `read_items(b)` appended.
pub fn read_items(items: Vec<Value>) -> Transcript {
    let mut transcript = Transcript::default();
    for item in items {
        push(item, Side::Input, &mut transcript);
    }
    transcript
}

/// Adds an element of a list of items to the transcript.
pub(super) fn push(value: Value, side: Side, transcript: &mut Transcript) {
    match read(value, side) {
        Item::Message(message, nodes) => {
            transcript.add(*message, nodes);
        }
        Item::Node(node) => transcript.nodes.push((*node).into()),
    }
}

pub(super) fn read(value: Value, side: Side) -> Item {
    let owner = match side {
        Side::Input => Role::User,
        Side::Output => Role::Assistant,
    };
    let object = match value {
        Value::Object(object) => object,
        Value::String(text) => return Item::Node(Box::new(Node::text(owner, text))),
        other => return Item::Node(Box::new(opaque(owner, OpaqueLevel::Item, "", other))),
    };
    let name = type_of(&object).to_owned();
    // An easy input message has no type.
    if name == "message" || (name.is_empty() && object.contains_key("role")) {
        let (message, nodes) = read_message(object, owner);
        return Item::Message(Box::new(message), nodes);
    }
    let named = object.get("role").and_then(Value::as_str);
    let role = named.map_or(owner, |role| Role::from(role.to_owned()));
    if name.starts_with("input_") || name == "output_text" {
        // The provider wants parts inside of a message, so the encoder puts one around it.
        return Item::Node(Box::new(parts::read(Value::Object(object), &role)));
    }
    Item::Node(Box::new(read_node(&name, object, role, side)))
}

fn read_message(object: Object, owner: Role) -> (Message, Vec<Node>) {
    let mut reader = Reader::new(object);
    let _ = reader.take("type", exactly("message"));
    let role = reader.take("role", filled).map_or(owner, Role::from);
    let mut nodes = Vec::new();
    let _ = reader.take_spelled("content", |value| {
        parts::read_all(value, &role, &mut nodes).map(|spelling| ((), spelling))
    });
    if nodes.is_empty() {
        // The agent stays in the layout. In a stream, the parts arrive later and get it then.
        nodes.push(Node::new(role, Kind::Empty));
    } else if let Some(agent) = agent(&mut reader) {
        for node in &mut nodes {
            node.agent = Some(agent.clone());
        }
    }
    let message = Message {
        id: reader.take("id", filled),
        place: Place::Conversation,
        phase: reader.take("phase", filled).map(Phase::from),
        native: Some(Native::new(ORIGIN, reader.finish())),
        ..Message::default()
    };
    (message, nodes)
}

fn agent(reader: &mut Reader) -> Option<String> {
    if !is_filled(reader.peek("agent")?.get("agent_name")) {
        return None;
    }
    reader
        .object("agent", |agent| agent.take("agent_name", filled))
        .flatten()
}

fn read_node(name: &str, mut object: Object, role: Role, side: Side) -> Node {
    if side == Side::Input
        && matches!(
            name,
            "compaction" | "compaction_summary" | "context_compaction"
        )
        && let Some(node) = object
            .get_mut("encrypted_content")
            .and_then(super::compaction::restore)
    {
        return node;
    }
    let mut reader = Reader::new(object);
    let Some(kind) = kind(name, side, &mut reader) else {
        let body = reader.into_object().map_or(Value::Null, Value::Object);
        return opaque(role, OpaqueLevel::Item, name, body);
    };
    let role = match &kind {
        Kind::ConfigUpdate(_) => reader.take("role", filled).map_or(Role::System, Role::from),
        Kind::ToolResult(_) => Role::Tool,
        Kind::BuiltinResult(result) if result.executor == Executor::Client => Role::Tool,
        _ => Role::Assistant,
    };
    let _ = reader.take_spelled("type", token);
    let id = reader.take("id", filled);
    let agent = agent(&mut reader);
    let cache = cache_breakpoint(&mut reader);
    let signature = match kind {
        Kind::Reasoning(_) | Kind::Compaction(_) => None,
        _ => reader.take("encrypted_content", sealed(ORIGIN)),
    };
    let mut node = Node::new(role, kind).with_native(ORIGIN, reader.finish());
    node.id = id;
    node.agent = agent;
    node.cache = cache;
    node.signature = signature;
    node
}

/// `None` leaves the reader untouched.
fn kind(name: &str, side: Side, reader: &mut Reader) -> Option<Kind> {
    let named = is_filled(reader.peek("name"));
    Some(match name {
        "function_call" if named => Kind::ToolCall(call(ToolSyntax::Function, reader)?),
        "custom_tool_call" if named => Kind::ToolCall(call(ToolSyntax::Custom, reader)?),
        "function_call_output" => Kind::ToolResult(result(ToolSyntax::Function, reader)),
        "custom_tool_call_output" => Kind::ToolResult(result(ToolSyntax::Custom, reader)),
        "reasoning" => Kind::Reasoning(Reasoning {
            text: thought(reader, "content", "reasoning_text"),
            summary: thought(reader, "summary", "summary_text"),
            sealed: reader.take("encrypted_content", sealed(ORIGIN)),
            ..Reasoning::default()
        }),
        "compaction" | "compaction_summary" | "context_compaction" => {
            Kind::Compaction(Compaction {
                sealed: reader.take("encrypted_content", sealed(ORIGIN)),
                ..Compaction::default()
            })
        }
        "configuration_update" | "additional_tools" => {
            Kind::ConfigUpdate(Box::new(read_update(name, reader)?))
        }
        "image_generation_call" => match media::read_generated(reader) {
            Some(media) => Kind::Media(Box::new(media)),
            None => Kind::BuiltinCall(builtin_call(name, reader)),
        },
        name if is_builtin_result(name) => Kind::BuiltinResult(builtin_result(name, side, reader)),
        name if is_builtin_call(name) => Kind::BuiltinCall(builtin_call(name, reader)),
        _ => return None,
    })
}

fn is_builtin_call(name: &str) -> bool {
    name.ends_with("_call")
        || name.starts_with("openrouter:")
        || matches!(name, "program" | "mcp_list_tools" | "mcp_approval_request")
}

fn is_builtin_result(name: &str) -> bool {
    name.ends_with("_call_output")
        || matches!(
            name,
            "program_output" | "tool_search_output" | "mcp_approval_response"
        )
}

fn call(syntax: ToolSyntax, reader: &mut Reader) -> Option<ToolCall> {
    Some(ToolCall {
        call_id: reader.take("call_id", filled),
        name: reader.take("name", filled)?,
        namespace: reader.take("namespace", filled),
        syntax,
        arguments: reader.take(arguments_member(syntax), json_text),
        caller: caller(reader),
        detached: reader.take("async", truth).is_some(),
    })
}

pub(super) fn arguments_member(syntax: ToolSyntax) -> &'static str {
    match syntax {
        ToolSyntax::Function => "arguments",
        ToolSyntax::Custom => "input",
    }
}

/// Text, also from a client that sends a structure where the protocol wants its JSON text.
fn json_text(value: Value) -> Parsed<String> {
    match value {
        Value::String(text) => Ok(text),
        Value::Null => Err(value),
        other => serialize_tool_call_json(&other).map_err(|_| other),
    }
}

fn result(syntax: ToolSyntax, reader: &mut Reader) -> ToolResult {
    let mut output = Vec::new();
    let _ = reader.take_spelled("output", |value| {
        let structure = match &value {
            Value::Object(object) => !object.contains_key("type"),
            Value::Bool(_) | Value::Number(_) => true,
            _ => false,
        };
        let value = match structure {
            true => Value::String(json_text(value)?),
            false => value,
        };
        parts::read_all(value, &Role::Tool, &mut output).map(|spelling| ((), spelling))
    });
    let status = reader.take_spelled("status", |value| {
        token(value).map(|(name, spelling)| (status(&name), spelling))
    });
    ToolResult {
        call_id: reader.take("call_id", filled),
        name: reader.take("name", filled),
        namespace: reader.take("namespace", filled),
        syntax,
        is_error: status == Some(ToolStatus::Failed),
        status,
        caller: caller(reader),
        output,
    }
}

pub(super) fn status(name: &str) -> ToolStatus {
    match name {
        "in_progress" => ToolStatus::Running,
        name => ToolStatus::from(name.to_owned()),
    }
}

/// Reads the parts of a thought that have the type `kind`.
fn thought(reader: &mut Reader, key: &str, kind: &'static str) -> Vec<ReasoningText> {
    if !is_list(reader.peek(key)) {
        return Vec::new();
    }
    let parts = reader.list(key, |value| {
        thought_part(value, kind).map(|part| (part, Slot::Typed(Spelling::Plain)))
    });
    parts.unwrap_or_default()
}

pub(super) fn thought_part(value: Value, kind: &str) -> Parsed<ReasoningText> {
    let readable = value.get("text").is_some_and(Value::is_string)
        && value
            .get("type")
            .is_some_and(|name| name == kind || name == "text");
    let mut part = match value {
        Value::Object(part) if readable => Reader::new(part),
        other => return Err(other),
    };
    if part.take("type", exactly(kind)).is_none() {
        let _ = part.take_spelled("type", token);
    }
    let text = part.take("text", string).unwrap_or_default();
    let layout = part.finish();
    let plain = layout.is_canonical(&["type", "text"]);
    Ok(ReasoningText {
        text,
        native: (!plain).then(|| Native::new(ORIGIN, layout)),
    })
}

fn caller(reader: &mut Reader) -> Option<Caller> {
    let native = reader.peek("caller")?;
    let direct = native.get("type")? == "direct";
    if !direct && !(native.get("type")? == "program" && is_filled(native.get("caller_id"))) {
        return None;
    }
    reader.object("caller", |caller| {
        let _ = caller.take_spelled("type", token);
        match direct {
            true => Caller::Model,
            false => Caller::Program {
                call_id: caller.take("caller_id", filled).unwrap_or_default(),
            },
        }
    })
}

/// The member that names the operation of a call.
pub(super) fn operation_member(tool: &BuiltinTool) -> &'static str {
    match tool {
        BuiltinTool::Agent => "action",
        _ => "name",
    }
}

/// The member that names the call.
pub(super) fn call_id_member(tool: &BuiltinTool) -> &'static str {
    match tool {
        BuiltinTool::Mcp => "approval_request_id",
        _ => "call_id",
    }
}

fn builtin_call(name: &str, reader: &mut Reader) -> BuiltinCall {
    let tool = builtin_tool(name);
    let search = (name == "web_search_call").then(|| super::search::read(reader));
    let local = reader
        .peek("environment")
        .is_some_and(|environment| environment.get("type").is_some_and(|kind| kind == "local"));
    let runs_here = match tool {
        BuiltinTool::Computer | BuiltinTool::ApplyPatch => true,
        BuiltinTool::Shell => local || name == "local_shell_call",
        _ => false,
    };
    BuiltinCall {
        executor: executor(reader, runs_here),
        call_id: reader.take("call_id", filled),
        name: reader.take(operation_member(&tool), filled),
        server: reader.take("server_label", filled),
        arguments: match tool {
            // The only call whose arguments are a structure.
            BuiltinTool::ToolSearch => reader.take("arguments", |value| {
                serialize_tool_call_json(&value).map_err(|_| value)
            }),
            _ => reader.take("arguments", string),
        },
        is_error: match &search {
            Some(search) => search.status == Some(ToolStatus::Failed),
            None => reader.take("status", exactly("failed")).is_some(),
        },
        search,
        caller: caller(reader),
        tool,
    }
}

fn builtin_result(name: &str, side: Side, reader: &mut Reader) -> BuiltinResult {
    let tool = builtin_tool(name);
    let runs_here = match tool {
        BuiltinTool::Computer | BuiltinTool::ApplyPatch | BuiltinTool::Mcp => true,
        BuiltinTool::Shell => side == Side::Input,
        _ => false,
    };
    BuiltinResult {
        sources: Vec::new(),
        executor: executor(reader, runs_here),
        call_id: reader.take(call_id_member(&tool), filled),
        is_error: reader.take("status", exactly("failed")).is_some(),
        caller: caller(reader),
        tools: if tool == BuiltinTool::ToolSearch {
            super::tools::read_all(reader, "tools")
        } else {
            Vec::new()
        },
        tool,
    }
}

/// Some tools run on either side, and their items say where.
fn executor(reader: &Reader, runs_here: bool) -> Executor {
    match reader.peek("execution").and_then(Value::as_str) {
        Some("client") => Executor::Client,
        Some("server") => Executor::Provider,
        _ if runs_here => Executor::Client,
        _ => Executor::Provider,
    }
}
