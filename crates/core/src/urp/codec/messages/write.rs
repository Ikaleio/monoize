//! Writes content blocks, which requests and responses share.

use super::media::media_block;
use super::{ORIGIN, builtin_tool, citations, image, tools};
use crate::urp::{
    BuiltinCall, BuiltinResult, BuiltinTool, Caller, Citation, Compaction, Kind, Layout, Losses,
    Node, Owner, Reasoning, ReasoningText, Role, Sealed, Spelling, Text, ToolCall, ToolResult,
    ToolStatus, ToolSyntax, Unsupported,
    codec::value::{Object, Put},
    codec::{seal, write_cache_control, write_opaque},
    tool_call_json::{integerize_json_floats, parse_tool_call_json},
};
use serde_json::{Map, Value, json};

/// Who reads the blocks.
#[derive(Debug, Clone, Copy)]
pub(super) enum Side<'a> {
    /// The provider accepts only the sealed state that it issued.
    Provider,
    /// The client gets any state in a form that it can bring back, see
    /// [`Client::issuer`](crate::urp::codec::Client).
    Client { issuer: Option<&'a str> },
}

impl Side<'_> {
    pub fn seal(self, sealed: Sealed) -> Option<String> {
        match self {
            Self::Provider => (sealed.origin == ORIGIN).then_some(sealed.value),
            Self::Client { issuer } => seal::close(sealed, ORIGIN, issuer),
        }
    }
}

pub(super) fn unsupported(what: &'static str) -> Unsupported {
    Unsupported {
        target: ORIGIN,
        what,
    }
}

/// Writes a list of blocks, or a bare string for one that arrived so. `None` when nothing is left.
pub(super) fn content(
    mut nodes: Vec<Node>,
    spelling: Option<&Spelling>,
    side: Side<'_>,
    losses: &mut Losses,
) -> Result<Option<Value>, Unsupported> {
    if spelling == Some(&Spelling::Plain)
        && let [node] = nodes.as_mut_slice()
        && node.native.is_none()
        && node.cache.is_none()
        && let Kind::Text(Text {
            text, citations, ..
        }) = &mut node.kind
        && citations.is_empty()
    {
        return Ok(Some(Value::String(std::mem::take(text))));
    }
    match side {
        Side::Provider => super::search::retain_signed(&mut nodes, losses),
        Side::Client { .. } => super::search::fill_titles(&mut nodes),
    }
    let mut blocks = Vec::with_capacity(nodes.len());
    for node in nodes {
        if matches!(side, Side::Client { .. }) && super::search::translated(&node) {
            if let Some(pair) = super::search::blocks(node) {
                blocks.extend(pair);
            }
            continue;
        }
        blocks.extend(block(node, side, losses)?);
    }
    Ok((!blocks.is_empty()).then_some(Value::Array(blocks)))
}

/// `None` when the node has no place in a message, which is then listed.
pub(super) fn block(
    mut node: Node,
    side: Side<'_>,
    losses: &mut Losses,
) -> Result<Option<Value>, Unsupported> {
    let native = node.layout(ORIGIN).is_some();
    let layout = node.take_layout(ORIGIN);
    let Node {
        id,
        msg: _,
        role,
        agent,
        cache,
        signature,
        kind,
        native: _,
    } = node;
    if agent.is_some() && !native {
        losses.add(Owner::Node, None, "agent");
    }
    let object = match kind {
        // The provider rejects an empty text block.
        Kind::Text(text) if !native && text.text.is_empty() => return Ok(None),
        Kind::Text(mut text) => {
            if matches!(side, Side::Provider) {
                text.citations.retain(super::search::signed);
            }
            text_block(text, losses)
        }
        Kind::Refusal(refusal) => text_block(
            Text {
                text: refusal.text,
                ..Text::default()
            },
            losses,
        ),
        Kind::Media(media) if is_markdown(&role, side, &layout) => text_block(
            Text {
                text: image::write(id, *media)?,
                ..Text::default()
            },
            losses,
        ),
        Kind::Media(media) => media_block(*media, &role, &layout, side, losses)?,
        Kind::Reasoning(reasoning) => match thinking_block(reasoning, native, side) {
            Some(object) => object,
            None => {
                losses.add(Owner::Node, None, "reasoning");
                return Ok(None);
            }
        },
        Kind::ToolCall(call) => tool_use(call, native, &layout)?,
        Kind::ToolResult(result) => tool_result(result, &layout, side, losses)?,
        Kind::BuiltinCall(call) if native => builtin_call(call, &layout)?,
        Kind::BuiltinResult(result) if native => builtin_result(result, &layout),
        Kind::BuiltinCall(BuiltinCall { tool, .. })
        | Kind::BuiltinResult(BuiltinResult { tool, .. }) => {
            if matches!(side, Side::Provider) && tool != BuiltinTool::WebSearch {
                return Err(unsupported("a call of a provider tool"));
            }
            losses.add(Owner::Node, None, tool.as_str());
            return Ok(None);
        }
        Kind::ConfigUpdate(update) if role == Role::Tool => {
            let name = update
                .tool_reference()
                .ok_or_else(|| unsupported("a tool reference"))?;
            let mut object = typed("tool_reference");
            object.put("tool_name", name);
            object
        }
        Kind::ConfigUpdate(update) => match update.tools {
            Some(change) => tools::write_change(change, losses)?,
            None => return Ok(None),
        },
        Kind::Compaction(compaction) => compaction_block(compaction, native, side, losses)?,
        Kind::Empty => return Ok(None),
        Kind::Opaque(opaque) if opaque.origin == ORIGIN => {
            return Ok(Some(write_opaque(opaque, cache.as_ref())));
        }
        Kind::Opaque(opaque) if opaque.notice => {
            losses.add(Owner::Node, Some(opaque.origin), opaque.name);
            return Ok(None);
        }
        Kind::Opaque(_) => return Err(unsupported("a native item of another protocol")),
    };
    let mut object = object;
    if let Some(signature) = signature {
        match side.seal(signature).filter(|_| native) {
            Some(signature) => object.put("signature", signature),
            None => losses.add(Owner::Node, None, "signature"),
        }
    }
    object.put_some("cache_control", cache.as_ref().map(write_cache_control));
    Ok(Some(Value::Object(layout.fill(object))))
}

/// An image of the model has no block, neither on its way to a client nor back.
fn is_markdown(role: &Role, side: Side<'_>, layout: &Layout) -> bool {
    let answered = *role == Role::Assistant && matches!(side, Side::Client { .. });
    (answered && layout.is_empty()) || layout.is_typed("text")
}

pub(super) fn typed(kind: &str) -> Object {
    let mut object = Map::new();
    object.put("type", kind);
    object
}

fn text_block(text: Text, losses: &mut Losses) -> Object {
    let mut object = typed("text");
    object.put("text", text.text);
    let citations = write_citations(text.citations, losses);
    if !citations.is_empty() {
        object.put("citations", citations);
    }
    object
}

fn write_citations(citations: Vec<Citation>, losses: &mut Losses) -> Vec<Value> {
    let mut written = Vec::with_capacity(citations.len());
    for citation in citations {
        match citations::write(citation) {
            Some(citation) => written.push(citation),
            None => losses.add(Owner::Node, None, "citations"),
        }
    }
    written
}

pub(super) fn joined(parts: Vec<ReasoningText>) -> Option<String> {
    let mut parts = parts.into_iter().map(|part| part.text);
    let first = parts.next()?;
    Some(parts.fold(first, |mut text, part| {
        if !text.is_empty() && !part.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(&part);
        text
    }))
}

/// The provider checks the signature of each thought and rejects one without it, so only its own
/// state can go back. A client of this protocol may still send an unsigned thought on purpose.
fn thinking_block(reasoning: Reasoning, native: bool, side: Side<'_>) -> Option<Object> {
    let Reasoning {
        text,
        summary,
        sealed,
        logprobs: _,
        redacted,
        summary_is_thinking: _,
        continues: _,
    } = reasoning;
    let unsigned = sealed.is_none();
    let signature = sealed.and_then(|sealed| side.seal(sealed));
    let provider = matches!(side, Side::Provider);
    if provider && signature.is_none() && !(native && unsigned) {
        return None;
    }
    if redacted {
        let mut object = typed("redacted_thinking");
        object.put("data", signature?);
        return Some(object);
    }
    let mut object = typed("thinking");
    let raw = joined(text).filter(|text| !text.is_empty());
    let shown = raw.or_else(|| joined(summary)).unwrap_or_default();
    object.put("thinking", shown);
    let missing = (!native).then(String::new);
    object.put_some("signature", signature.or(missing));
    Some(object)
}

/// The arguments of a call as an object. Some Chat providers send an empty text for a call without
/// arguments.
fn input(arguments: Option<String>, native: bool) -> Result<Option<Value>, Unsupported> {
    let incomplete = || unsupported("a tool call with incomplete arguments");
    let arguments = match arguments {
        Some(arguments) if !arguments.trim().is_empty() => arguments,
        None if native => return Ok(None),
        _ => return Ok(Some(json!({}))),
    };
    let mut input = parse_tool_call_json(&arguments).map_err(|_| incomplete())?;
    if !native {
        if !input.is_object() {
            return Err(incomplete());
        }
        // Clients of this protocol read a whole number as an integer only.
        integerize_json_floats(&mut input);
    }
    Ok(Some(input))
}

fn tool_use(call: ToolCall, native: bool, layout: &Layout) -> Result<Object, Unsupported> {
    let ToolCall {
        call_id,
        name,
        namespace,
        syntax,
        arguments,
        caller,
        detached: _,
    } = call;
    if syntax == ToolSyntax::Custom {
        return Err(unsupported("a tool call with free text"));
    }
    let mut object = typed("tool_use");
    object.put_some(
        "id",
        crate::urp::codec::adapt::client_call_id(call_id, native),
    );
    object.put("name", name);
    object.put_some("input", input(arguments, native)?);
    object.put_some("toolset_name", namespace);
    object.put_some("caller", write_caller(caller, native, layout));
    Ok(object)
}

fn write_caller(caller: Option<Caller>, native: bool, layout: &Layout) -> Option<Value> {
    let caller = caller.filter(|_| native)?;
    let direct = caller == Caller::Model;
    let token = layout
        .nested("caller")
        .and_then(|caller| caller.token("type", |kind| (kind == "direct") == direct));
    Some(match caller {
        Caller::Model => json!({"type": "direct"}),
        Caller::Program { call_id } => {
            json!({"type": token.unwrap_or(tools::PROGRAM), "tool_id": call_id})
        }
    })
}

fn tool_result(
    result: ToolResult,
    layout: &Layout,
    side: Side<'_>,
    losses: &mut Losses,
) -> Result<Object, Unsupported> {
    let native = !layout.is_empty();
    let ToolResult {
        call_id,
        name: _,
        namespace,
        syntax: _,
        is_error,
        status,
        caller: _,
        output,
    } = result;
    let mut object = typed("tool_result");
    object.put_some("tool_use_id", call_id);
    object.put_some("toolset_name", namespace.filter(|_| native));
    let spelling = layout.spelling("content").cloned();
    let spelling = if native {
        spelling
    } else {
        Some(Spelling::Plain)
    };
    let written = content(output, spelling.as_ref(), side, losses)?;
    let written = written.or_else(|| (!native).then(|| Value::String(String::new())));
    object.put_some("content", written);
    // A failed status already says so, unless the object said it twice.
    if is_error && (layout.is_typed("is_error") || status != Some(ToolStatus::Failed)) {
        object.put("is_error", true);
    }
    match status {
        Some(status) if native => object.put("status", status.as_str()),
        Some(ToolStatus::Running | ToolStatus::Incomplete) => {
            losses.add(Owner::Node, None, "status")
        }
        _ => {}
    }
    Ok(object)
}

fn builtin_call(call: BuiltinCall, layout: &Layout) -> Result<Object, Unsupported> {
    let BuiltinCall {
        tool,
        search,
        executor: _,
        call_id,
        name,
        server,
        arguments,
        is_error: _,
        caller,
    } = call;
    let mut object;
    if tool == BuiltinTool::Mcp {
        object = typed("mcp_tool_use");
        object.put_some("name", name);
        object.put_some("server_name", server);
    } else {
        object = typed("server_tool_use");
        let token = layout.token("name", |name| builtin_tool(name) == tool);
        object.put("name", token.unwrap_or(tool.as_str()));
    }
    object.put_some("id", call_id);
    if let Some(search) = search {
        let mut value = super::search::input(*search);
        if let (Some(Value::Object(typed)), Some(Value::Object(extra))) =
            (&mut value, input(arguments, true)?)
        {
            typed.extend(extra);
        }
        object.put_some("input", value);
    } else {
        object.put_some("input", input(arguments, true)?);
    }
    object.put_some("caller", write_caller(caller, true, layout));
    Ok(object)
}

fn builtin_result(result: BuiltinResult, layout: &Layout) -> Object {
    let BuiltinResult {
        tool,
        sources,
        executor: _,
        call_id,
        is_error,
        caller,
        tools: _,
    } = result;
    let token = layout.token("type", |kind| builtin_tool(kind) == tool);
    let mut object = match token {
        Some(token) => typed(token),
        None => typed(&format!("{}_tool_result", tool.as_str())),
    };
    object.put_some("tool_use_id", call_id);
    if !sources.is_empty() {
        object.put(
            "content",
            crate::urp::codec::search::write_sources(sources, ORIGIN),
        );
    }
    if is_error && (tool != BuiltinTool::WebSearch || layout.is_typed("is_error")) {
        object.put("is_error", true);
    }
    object.put_some("caller", write_caller(caller, true, layout));
    object
}

fn compaction_block(
    compaction: Compaction,
    native: bool,
    side: Side<'_>,
    losses: &mut Losses,
) -> Result<Object, Unsupported> {
    let Compaction {
        summary,
        sealed,
        tool_changes,
    } = compaction;
    let encrypted = sealed.is_some();
    let sealed = sealed.and_then(|sealed| side.seal(sealed));
    if encrypted && sealed.is_none() && summary.is_none() {
        return Err(unsupported("an encrypted summary"));
    }
    if !native && matches!(side, Side::Provider) {
        let text = summary.unwrap_or_default();
        return Ok(text_block(
            Text {
                text,
                ..Text::default()
            },
            losses,
        ));
    }
    let mut object = typed("compaction");
    if !native || summary.is_some() {
        object.put("content", summary);
    }
    object.put_some("encrypted_content", sealed);
    if !tool_changes.is_empty() {
        let mut changes = Vec::with_capacity(tool_changes.len());
        for change in tool_changes {
            changes.push(Value::Object(tools::write_change(change, losses)?));
        }
        object.put("tool_changes", changes);
    }
    Ok(object)
}
