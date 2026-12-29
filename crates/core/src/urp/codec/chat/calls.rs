//! Tool calls: the entries of `tool_calls`, and the `function_call` member of old clients.

use super::{ORIGIN, google_signature};
use crate::urp::{
    Kind, Layout, Losses, Node, OpaqueLevel, Owner, Reader, Role, Slot, Spelling, ToolCall,
    ToolSyntax,
    codec::opaque,
    codec::value::{Object, Put, filled, is_filled, token},
    tool_call_json::{integerize_tool_call_arguments_json, parse_tool_call_json},
};
use serde_json::{Map, Value};
use std::borrow::Cow;

/// The name of an opaque node that came from this list.
pub(super) const CALLS: &str = "tool_calls";

/// The member that holds the call, and the one in it that holds the arguments.
pub(super) fn members(syntax: ToolSyntax) -> (&'static str, &'static str) {
    match syntax {
        ToolSyntax::Function => ("function", "arguments"),
        ToolSyntax::Custom => ("custom", "input"),
    }
}

pub(super) fn syntax_of(call: &Value) -> ToolSyntax {
    match call.get("custom") {
        Some(Value::Object(_)) => ToolSyntax::Custom,
        _ => ToolSyntax::Function,
    }
}

/// Reads one entry of `tool_calls`.
pub(super) fn read(value: Value) -> Node {
    let syntax = syntax_of(&value);
    let (member, _) = members(syntax);
    let named = value
        .get(member)
        .is_some_and(|inner| is_filled(inner.get("name")));
    let object = match value {
        Value::Object(object) if named => object,
        other => return opaque(ORIGIN, Role::Assistant, OpaqueLevel::Part, CALLS, other),
    };
    let mut reader = Reader::new(object);
    let call_id = reader.take("id", filled);
    let _ = reader.take_spelled("type", token);
    let signature = google_signature(&mut reader);
    let (name, arguments) = reader
        .object(member, |inner| read_body(inner, syntax))
        .unwrap_or_default();
    let mut node = node(call_id, name, syntax, arguments).with_native(ORIGIN, reader.finish());
    node.signature = signature;
    node
}

/// Reads `function_call`, which has no id.
pub(super) fn read_function_call(reader: &mut Reader) -> Option<Node> {
    if !is_filled(reader.peek("function_call")?.get("name")) {
        return None;
    }
    reader.take_slot("function_call", |value| {
        let Value::Object(object) = value else {
            return Err(value);
        };
        let mut inner = Reader::new(object);
        let (name, arguments) = read_body(&mut inner, ToolSyntax::Function);
        let node = node(None, name, ToolSyntax::Function, arguments);
        Ok((
            node.with_native(ORIGIN, inner.finish()),
            Slot::Typed(Spelling::Plain),
        ))
    })
}

pub(super) fn node(
    call_id: Option<String>,
    name: String,
    syntax: ToolSyntax,
    arguments: Option<String>,
) -> Node {
    Node::new(
        Role::Assistant,
        Kind::ToolCall(ToolCall {
            call_id,
            name,
            namespace: None,
            syntax,
            arguments,
            caller: None,
            detached: false,
        }),
    )
}

fn read_body(reader: &mut Reader, syntax: ToolSyntax) -> (String, Option<String>) {
    let name = reader.take("name", filled).unwrap_or_default();
    (name, read_arguments(reader, syntax))
}

pub(super) fn read_arguments(reader: &mut Reader, syntax: ToolSyntax) -> Option<String> {
    reader.take_slot(members(syntax).1, |value| match value {
        Value::String(text) => Ok((text, Slot::Typed(Spelling::Plain))),
        // Ollama sends an object instead of its text.
        Value::Object(_) => Ok((value.to_string(), Slot::Object(Layout::default()))),
        other => Err(other),
    })
}

/// Whether the call goes into `function_call`.
pub(super) fn is_function_call(node: &Node) -> bool {
    node.layout(ORIGIN)
        .is_some_and(|layout| layout.is_typed("name"))
}

pub(super) fn write_function_call(call: ToolCall, layout: Layout, losses: &mut Losses) -> Value {
    let native = !layout.is_empty();
    let body = write_body(call, native, &layout, losses).1;
    Value::Object(layout.fill(body))
}

/// Writes one entry of `tool_calls`. `object` holds the members that an entry can have besides the
/// call.
pub(super) fn write(
    call: ToolCall,
    mut object: Object,
    layout: Layout,
    losses: &mut Losses,
) -> Value {
    let native = !layout.is_empty();
    let member = members(call.syntax).0;
    let empty = Layout::default();
    let inner = layout.nested(member).unwrap_or(&empty);
    let (call_id, body) = write_body(call, native, inner, losses);
    object.put_some(
        "id",
        crate::urp::codec::adapt::client_call_id(call_id, native),
    );
    let known = |kind: &str| kind == member;
    if !native || layout.is_typed("type") {
        object.put("type", layout.token("type", known).unwrap_or(member));
    }
    object.put(member, body);
    Value::Object(layout.fill(object))
}

fn write_body(
    call: ToolCall,
    native: bool,
    layout: &Layout,
    losses: &mut Losses,
) -> (Option<String>, Object) {
    let ToolCall {
        call_id,
        name,
        namespace,
        syntax,
        arguments,
        caller,
        detached,
    } = call;
    for (present, path) in [
        (namespace.is_some(), "namespace"),
        (caller.is_some() && !native, "caller"),
        (detached, "detached"),
    ] {
        if present {
            losses.add(Owner::Node, None, path);
        }
    }
    let member = members(syntax).1;
    let mut object = Map::new();
    object.put("name", name);
    match arguments {
        Some(text) if layout.nested(member).is_some() => {
            let parsed = parse_tool_call_json(&text).ok();
            object.put(member, parsed.unwrap_or(Value::String(text)));
        }
        Some(text) if native || syntax == ToolSyntax::Custom => object.put(member, text),
        None if native => {}
        arguments => object.put(member, portable(arguments.unwrap_or_default(), syntax)),
    }
    (call_id, object)
}

/// Arguments of another protocol. Clients read whole numbers as integers only, and an empty text is
/// no JSON.
pub(super) fn portable(arguments: String, syntax: ToolSyntax) -> String {
    if syntax == ToolSyntax::Custom {
        return arguments;
    }
    if arguments.trim().is_empty() {
        return "{}".to_owned();
    }
    match integerize_tool_call_arguments_json(&arguments) {
        Cow::Owned(rewritten) => rewritten,
        Cow::Borrowed(_) => arguments,
    }
}
