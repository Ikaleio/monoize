//! Writes items, which the input of a request and the output of a response share.

use super::items::{arguments_member, call_id_member, operation_member, status};
use super::{
    ORIGIN, builtin_tool, media, new_id, parts, tools, type_of, typed, unsupported, write_opaque,
};
use crate::payload;
use crate::urp::{
    BuiltinCall, BuiltinResult, BuiltinTool, Caller, Compaction, Kind, Layout, Losses, Message,
    Node, Owner, Reasoning, ReasoningText, Role, Sealed, Spelling, ToolCall, ToolResult,
    ToolStatus, ToolSyntax, Unsupported,
    codec::openai::write_cache_breakpoint,
    codec::seal,
    codec::value::{Object, Put},
    tool_call_json::{parse_tool_call_json, tool_call_arguments_for_wire},
};
use serde_json::{Value, json};

/// Who gets the items.
#[derive(Debug, Clone, Copy)]
pub(super) enum Receiver<'a> {
    /// The provider reads state that it issued itself, and nothing else.
    Provider,
    /// A client brings state back that it cannot read, also that of another protocol. See
    /// [`Client::issuer`](crate::urp::codec::Client).
    Client(Option<&'a str>),
}

impl Receiver<'_> {
    fn seal(self, sealed: Sealed) -> Option<String> {
        match self {
            Self::Provider => (sealed.origin == ORIGIN).then_some(sealed.value),
            Self::Client(issuer) => seal::close(sealed, ORIGIN, issuer),
        }
    }
}

pub(super) struct ItemWriter<'a> {
    pub receiver: Receiver<'a>,
    pub losses: &'a mut Losses,
}

impl ItemWriter<'_> {
    /// Writes a node that is an item of its own. `None` when the receiver has no use for it, which
    /// is then listed.
    pub fn item(&mut self, mut node: Node) -> Result<Option<Object>, Unsupported> {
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
        let mut object = match kind {
            Kind::Reasoning(reasoning) => match self.reasoning(reasoning, native) {
                Some(object) => object,
                None => {
                    self.losses.add(Owner::Node, None, "reasoning");
                    return Ok(None);
                }
            },
            Kind::ToolCall(call) => tool_call(call, native),
            Kind::ToolResult(result) => self.tool_result(result, native, &layout)?,
            Kind::Media(media) => media::write_generated(*media, &layout)?,
            Kind::BuiltinCall(call)
                if native
                    || (call.tool == BuiltinTool::WebSearch
                        && (matches!(self.receiver, Receiver::Client(_))
                            || call
                                .search
                                .as_ref()
                                .is_some_and(|search| search.action.is_some())))
                    || (call.tool == BuiltinTool::ToolSearch
                        && call.executor == crate::urp::Executor::Client) =>
            {
                builtin_call(call, &layout)?
            }
            Kind::BuiltinResult(result) if native => builtin_result(result, &layout, self.losses)?,
            Kind::BuiltinCall(BuiltinCall {
                tool: BuiltinTool::ImageGeneration,
                ..
            }) if matches!(self.receiver, Receiver::Client(_)) => media::no_image(),
            Kind::BuiltinCall(BuiltinCall { tool, .. })
            | Kind::BuiltinResult(BuiltinResult { tool, .. }) => {
                let answer = matches!(self.receiver, Receiver::Client(_));
                if !answer && tool != BuiltinTool::WebSearch {
                    return Err(unsupported("a call of a provider tool"));
                }
                self.losses.add(Owner::Node, None, tool.as_str());
                return Ok(None);
            }
            Kind::ConfigUpdate(update) => {
                let mut object = tools::write_update(*update, &layout, self.losses)?;
                if !native {
                    object.put("role", "developer");
                } else if layout.is_typed("role") {
                    object.put("role", role.as_str());
                }
                object
            }
            Kind::Compaction(compaction) => self.compaction(compaction, native, &layout)?,
            Kind::Opaque(opaque) if opaque.origin == ORIGIN => {
                return match write_opaque(opaque, cache.as_ref()) {
                    Value::Object(object) => Ok(Some(object)),
                    _ => Err(unsupported("an item that is not an object")),
                };
            }
            Kind::Opaque(opaque) if opaque.notice => {
                self.losses
                    .add(Owner::Node, Some(opaque.origin), opaque.name);
                return Ok(None);
            }
            Kind::Opaque(_) => return Err(unsupported("a native item of another protocol")),
            Kind::Text(_) | Kind::Refusal(_) | Kind::Empty => return Ok(None),
        };
        object.put_some("id", id);
        object.put_some("agent", agent.map(|name| json!({"agent_name": name})));
        match signature
            .filter(|_| native)
            .map(|state| self.receiver.seal(state))
        {
            Some(Some(state)) => object.put("encrypted_content", state),
            Some(None) => self.losses.add(Owner::Node, None, "signature"),
            None => {}
        }
        if let Some(cache) = &cache {
            write_cache_breakpoint(cache, &mut object);
        }
        Ok(Some(layout.fill(object)))
    }

    /// Writes the state of a node that has no member for it as a thought without text. The client
    /// brings it back in the same place. A provider cannot read it.
    pub fn carrier(&mut self, signature: Sealed) -> Option<Object> {
        let state = match self.receiver {
            Receiver::Client(_) if signature.origin != ORIGIN => self.receiver.seal(signature),
            _ => None,
        };
        let Some(state) = state else {
            self.losses.add(Owner::Node, None, "signature");
            return None;
        };
        let mut object = typed("reasoning");
        object.put("summary", Vec::<Value>::new());
        object.put("encrypted_content", state);
        Some(object)
    }

    /// The provider checks the encrypted form of a thought, so only its own state can go back. Raw
    /// reasoning needs none.
    fn reasoning(&mut self, reasoning: Reasoning, native: bool) -> Option<Object> {
        let Reasoning {
            text,
            summary,
            sealed,
            logprobs: _,
            redacted: _,
            summary_is_thinking: _,
            continues: _,
        } = reasoning;
        let state = match sealed {
            Some(sealed) => match (self.receiver.seal(sealed), self.receiver) {
                (None, Receiver::Provider) => return None,
                (state, _) => state,
            },
            None => None,
        };
        let shown = native || matches!(self.receiver, Receiver::Client(_));
        if !shown && state.is_none() && text.is_empty() {
            return None;
        }
        let mut object = typed("reasoning");
        let (mut summary, mut text) = (summary, text);
        if !native {
            // Another protocol shows an empty thought this way.
            for parts in [&mut summary, &mut text] {
                if parts.iter().all(|part| part.text.is_empty()) {
                    parts.clear();
                }
            }
        }
        if !summary.is_empty() || !native {
            object.put("summary", thought(summary, "summary_text"));
        }
        if !text.is_empty() {
            object.put("content", thought(text, "reasoning_text"));
        }
        object.put_some("encrypted_content", state);
        Some(object)
    }

    fn tool_result(
        &mut self,
        result: ToolResult,
        native: bool,
        layout: &Layout,
    ) -> Result<Object, Unsupported> {
        let ToolResult {
            call_id,
            name,
            namespace,
            syntax,
            is_error,
            status: state,
            caller,
            mut output,
        } = result;
        let mut object = typed(match syntax {
            ToolSyntax::Function => "function_call_output",
            ToolSyntax::Custom => "custom_tool_call_output",
        });
        object.put_some("call_id", call_id);
        object.put_some("name", name.filter(|_| native));
        object.put_some("namespace", namespace.filter(|_| native));
        object.put_some("caller", caller.map(write_caller));
        match state {
            Some(state) if native => {
                let token = layout.token("status", |name| status(name) == state);
                object.put("status", token.unwrap_or(state.as_str()));
            }
            Some(ToolStatus::Running) if matches!(self.receiver, Receiver::Provider) => {
                // The model would take it for the final result.
                return Err(unsupported("the result of a tool that is still running"));
            }
            Some(ToolStatus::Running | ToolStatus::Incomplete) => {
                self.losses.add(Owner::Node, None, "status");
            }
            _ => {}
        }
        if is_error && !native {
            mark_error(&mut output);
        }
        let spelling = if native {
            layout.spelling("output").cloned()
        } else {
            Some(Spelling::Plain)
        };
        let output = parts::write_all(output, spelling.as_ref(), self.losses)?;
        // The protocol requires the member, also for a result without content.
        object.put_some("output", output.or((!native).then(|| Value::from(""))));
        Ok(object)
    }

    fn compaction(
        &mut self,
        compaction: Compaction,
        native: bool,
        layout: &Layout,
    ) -> Result<Object, Unsupported> {
        let Compaction {
            summary,
            sealed,
            tool_changes: _,
        } = compaction;
        let state = match (self.receiver, sealed) {
            (Receiver::Client(model), Some(state)) if native && seal::enveloped(&state.value) => {
                let mut relay = Object::new();
                relay.put("encrypted_content", state.value);
                let value =
                    seal::checkpoint(Value::Object(relay), model.unwrap_or_default(), ORIGIN)
                        .map_err(|_| unsupported("an encrypted summary"))?;
                Some(value)
            }
            (_, sealed) => sealed.and_then(|sealed| self.receiver.seal(sealed)),
        };
        if !native && state.is_none() {
            let Some(summary) = summary else {
                return Err(unsupported("an encrypted summary"));
            };
            let summary = Node::text(Role::Assistant, summary);
            let written = self.message(Message::default(), vec![summary])?;
            return Ok(written.unwrap_or_default());
        }
        let kind = layout.token("type", |kind| kind.contains("compaction"));
        let mut object = typed(kind.unwrap_or("compaction"));
        object.put_some("encrypted_content", state);
        Ok(object)
    }

    /// Writes a message around its parts. `None` when it has lost all of them.
    pub fn message(
        &mut self,
        message: Message,
        nodes: Vec<Node>,
    ) -> Result<Option<Object>, Unsupported> {
        let Message {
            id,
            place: _,
            phase,
            // The encoder of a request leaves out an expired message, and any other one is seen.
            until_next_user: _,
            cache,
            native,
        } = message;
        let layout = native.and_then(|native| native.into_layout(ORIGIN));
        let native = layout.is_some();
        let layout = layout.unwrap_or_default();
        let Some(first) = nodes.first() else {
            return Ok(None);
        };
        let role = match &first.role {
            Role::Other(_) if !native => {
                return Err(unsupported("a message with an unknown role"));
            }
            // Context that a client labels as tool output, without a call to answer.
            Role::Tool if !native => "user".to_owned(),
            role => role.as_str().to_owned(),
        };
        let agent = first.agent.clone();
        let empty = matches!(nodes.as_slice(), [node] if node.kind == Kind::Empty);
        let spelling = match self.receiver {
            _ if native => layout.spelling("content").cloned(),
            Receiver::Provider => Some(Spelling::Plain),
            Receiver::Client(_) => None,
        };
        let content = parts::write_all(nodes, spelling.as_ref(), self.losses)?;
        if content.is_none() && !(empty && native) {
            return Ok(None);
        }
        let mut object = Object::new();
        if !native || layout.is_typed("type") {
            object.put("type", "message");
        }
        object.put_some("id", id);
        object.put("role", role);
        object.put_some("content", content);
        object.put_some("phase", phase.map(|phase| phase.as_str().to_owned()));
        object.put_some("agent", agent.map(|name| json!({"agent_name": name})));
        if cache.is_some() {
            self.losses.add(Owner::Message, None, "cache");
        }
        Ok(Some(layout.fill(object)))
    }
}

/// Gives an item the ids that a client needs to refer to it.
pub(super) fn identify(item: &mut Object) {
    let prefix = match type_of(item) {
        "message" => "msg",
        "reasoning" => "rs",
        "function_call" => "fc",
        "function_call_output" => "fco",
        "custom_tool_call" => "ctc",
        "custom_tool_call_output" => "ctco",
        "tool_search_call" => "tsc",
        "image_generation_call" => "ig",
        "web_search_call" => "ws",
        "compaction" => "cmp",
        _ => "item",
    };
    if matches!(prefix, "fc" | "ctc") {
        let id = item.entry("call_id");
        id.or_insert_with(|| new_id("call").into());
    }
    item.entry("id").or_insert_with(|| new_id(prefix).into());
}

/// Whether the provider reports a status for items of this type.
pub(super) fn has_status(item: &Object) -> bool {
    matches!(type_of(item), "message" | "function_call")
}

/// The protocol has no flag for a failed call, so the output says it.
fn mark_error(output: &mut Vec<Node>) {
    match output.first_mut().map(|node| &mut node.kind) {
        // A text on disk cannot stand inside other JSON.
        Some(Kind::Text(text)) if payload::has_large_text(&text.text) => {
            text.text.insert_str(0, "Error: ");
        }
        Some(Kind::Text(text)) => {
            let error = std::mem::take(&mut text.text);
            text.text = json!({"error": error}).to_string();
        }
        _ => output.insert(0, Node::text(Role::Tool, "Error")),
    }
}

fn thought(parts: Vec<ReasoningText>, kind: &str) -> Vec<Value> {
    let write = |ReasoningText { text, native }| {
        let layout = native.and_then(|native| native.into_layout(ORIGIN));
        let layout = layout.unwrap_or_default();
        // Some vendors call every part `text`.
        let token = layout.token("type", |name| name == "text");
        let mut object = typed(token.unwrap_or(kind));
        object.put("text", text);
        Value::Object(layout.fill(object))
    };
    parts.into_iter().map(write).collect()
}

fn write_caller(caller: Caller) -> Value {
    match caller {
        Caller::Model => json!({"type": "direct"}),
        Caller::Program { call_id } => json!({"type": "program", "caller_id": call_id}),
    }
}

fn tool_call(call: ToolCall, native: bool) -> Object {
    let ToolCall {
        call_id,
        name,
        namespace,
        syntax,
        arguments,
        caller,
        detached,
    } = call;
    let mut object = typed(match syntax {
        ToolSyntax::Function => "function_call",
        ToolSyntax::Custom => "custom_tool_call",
    });
    object.put_some("call_id", call_id);
    object.put("name", name);
    object.put_some("namespace", namespace);
    let arguments = match (arguments, syntax) {
        (arguments, _) if native => arguments,
        // Clients such as Codex read a whole number as an integer only.
        (Some(arguments), ToolSyntax::Function) if !arguments.is_empty() => {
            Some(tool_call_arguments_for_wire(arguments))
        }
        (_, ToolSyntax::Function) => Some("{}".to_owned()),
        (input, ToolSyntax::Custom) => Some(input.unwrap_or_default()),
    };
    object.put_some(arguments_member(syntax), arguments);
    object.put_some("caller", caller.filter(|_| native).map(write_caller));
    if detached {
        object.put("async", true);
    }
    object
}

fn builtin_call(call: BuiltinCall, layout: &Layout) -> Result<Object, Unsupported> {
    let BuiltinCall {
        tool,
        search,
        executor,
        call_id,
        name,
        server,
        arguments,
        is_error,
        caller,
    } = call;
    let token = layout.token("type", |kind| builtin_tool(kind) == tool);
    let mut object = match token {
        Some(token) => typed(token),
        None => typed(&format!("{}_call", tool.as_str())),
    };
    if tool == BuiltinTool::WebSearch && layout.is_empty() {
        object.put_some("id", call_id.map(|id| format!("ws_{id}")));
    } else {
        object.put_some("call_id", call_id);
    }
    object.put_some(operation_member(&tool), name);
    object.put_some("server_label", server);
    if tool == BuiltinTool::ToolSearch
        && layout.is_empty()
        && executor == crate::urp::Executor::Client
    {
        object.put("execution", "client");
        object.put("status", "completed");
        if arguments.is_none() {
            object.put("arguments", json!({}));
        }
    }
    match arguments {
        Some(arguments) if tool == BuiltinTool::ToolSearch => {
            let arguments = parse_tool_call_json(&arguments)
                .map_err(|_| unsupported("a tool search with incomplete arguments"))?;
            object.put("arguments", arguments);
        }
        _ if tool == BuiltinTool::WebSearch && layout.is_empty() => {}
        arguments => object.put_some("arguments", arguments),
    }
    match search {
        Some(search) => super::search::write(*search, layout, &mut object),
        None => put_status(is_error, layout, &mut object),
    }
    object.put_some(
        "caller",
        caller.filter(|_| !layout.is_empty()).map(write_caller),
    );
    Ok(object)
}

fn builtin_result(
    result: BuiltinResult,
    layout: &Layout,
    losses: &mut Losses,
) -> Result<Object, Unsupported> {
    let BuiltinResult {
        tool,
        sources: _,
        executor: _,
        call_id,
        is_error,
        caller,
        tools,
    } = result;
    let token = layout.token("type", |kind| builtin_tool(kind) == tool);
    let mut object = match token {
        Some(token) => typed(token),
        None => typed(&format!("{}_call_output", tool.as_str())),
    };
    object.put_some(call_id_member(&tool), call_id);
    if !tools.is_empty() || (tool == BuiltinTool::ToolSearch && layout.is_typed("tools")) {
        object.put("tools", tools::write_all(tools, losses)?);
    }
    put_status(is_error, layout, &mut object);
    object.put_some("caller", caller.map(write_caller));
    Ok(object)
}

/// Any status but `failed` stays in the layout.
fn put_status(is_error: bool, layout: &Layout, object: &mut Object) {
    if is_error {
        object.put("status", "failed");
    } else if layout.is_typed("status") {
        object.put("status", "completed");
    }
}
