//! Tool definitions, tool changes and the tool choice.

use super::write::unsupported;
use super::{ORIGIN, builtin_tool};
use crate::urp::{
    AllowedMode, BuiltinTool, ConfigUpdate, Kind, Layout, Losses, Native, Owner, Reader,
    SearchOptions, Slot, Spelling, Tool, ToolCaller, ToolChange, ToolChoice, ToolEntry, ToolRef,
    ToolSpec, ToolSyntax, Unsupported,
    codec::adapt::refers_to,
    codec::value::{
        Object, Parsed, Put, boolean, filled, is_filled, json_schema, string, token, unsigned,
    },
    codec::{cache_control, schema, search, write_cache_control},
};
use serde_json::{Map, Value, json};

pub(super) fn reference(name: String) -> Kind {
    let reference = ToolRef::Client {
        name,
        namespace: None,
        syntax: ToolSyntax::Function,
    };
    Kind::ConfigUpdate(Box::new(ConfigUpdate {
        tools: Some(ToolChange::Edit {
            add: vec![ToolEntry::Enable(reference)],
            remove: Vec::new(),
        }),
        ..ConfigUpdate::default()
    }))
}

/// Messages calls a tool with a schema `custom`, or gives it no type.
pub(super) fn read(value: Value) -> Parsed<Tool> {
    let Value::Object(object) = value else {
        return Err(value);
    };
    let builtin = match object.get("type") {
        None | Some(Value::Null) => None,
        Some(Value::String(kind)) if kind == "custom" => None,
        Some(Value::String(kind)) if !kind.is_empty() => Some(builtin_tool(kind)),
        Some(_) => return Err(Value::Object(object)),
    };
    if builtin.is_none() && !is_filled(object.get("name")) {
        return Err(Value::Object(object));
    }
    let mut reader = Reader::new(object);
    let _ = reader.take_spelled("type", token);
    let name = reader.take("name", filled);
    let description = reader.take("description", string);
    let spec = match builtin {
        None => ToolSpec::Function {
            parameters: reader.take("input_schema", json_schema),
            output_schema: None,
            strict: reader.take("strict", boolean),
        },
        Some(tool) => ToolSpec::Builtin {
            search: search_options(&mut reader, &tool),
            tool,
            origin: ORIGIN,
            server: reader.take("mcp_server_name", filled),
            model: reader.take("model", filled),
            image: None,
            mask: None,
            client_search: None,
        },
    };
    Ok(Tool {
        name,
        description,
        spec,
        callers: callers(&mut reader),
        deferred: reader.take("defer_loading", boolean),
        detached: None,
        cache: cache_control(&mut reader),
        group: None,
        native: Some(Native::new(ORIGIN, reader.finish())),
    })
}

fn search_options(reader: &mut Reader, tool: &BuiltinTool) -> Option<Box<SearchOptions>> {
    let mut options = SearchOptions {
        location: search::read_location(reader),
        ..SearchOptions::default()
    };
    if *tool == BuiltinTool::WebSearch {
        options.max_uses = reader.take("max_uses", unsigned);
    }
    search::read_domains(reader, &mut options);
    (options != SearchOptions::default()).then(|| Box::new(options))
}

/// The caller behind a native name such as `direct` or `code_execution_20260120`.
fn caller(name: &str) -> Option<ToolCaller> {
    match name {
        "direct" => Some(ToolCaller::Model),
        name if name.starts_with("code_execution") => Some(ToolCaller::Program),
        _ => None,
    }
}

fn callers(reader: &mut Reader) -> Vec<ToolCaller> {
    let readable = reader
        .peek("allowed_callers")
        .and_then(Value::as_array)
        .is_some_and(|names| {
            let known = |name: &Value| name.as_str().and_then(caller).is_some();
            !names.is_empty() && names.iter().all(known)
        });
    if !readable {
        return Vec::new();
    }
    let callers = reader.list("allowed_callers", |value| {
        let (name, spelling) = token(value)?;
        match caller(&name) {
            Some(caller) => Ok((caller, Slot::Typed(spelling))),
            None => Err(Value::String(name)),
        }
    });
    callers.unwrap_or_default()
}

/// Reads the `tool` of a `tool_addition` or a `tool_removal`.
pub(super) fn read_change(removal: bool, value: Value) -> Result<(ToolChange, Slot), Value> {
    let Value::Object(object) = value else {
        return Err(value);
    };
    let mut reader = Reader::new(object);
    let Some(entry) = entry(removal, &mut reader) else {
        return Err(reader.into_object().map_or(Value::Null, Value::Object));
    };
    let _ = reader.take_spelled("type", token);
    let change = match entry {
        ToolEntry::Enable(tool) if removal => ToolChange::Edit {
            add: Vec::new(),
            remove: vec![tool],
        },
        entry => ToolChange::Edit {
            add: vec![entry],
            remove: Vec::new(),
        },
    };
    Ok((change, Slot::Object(reader.finish())))
}

/// `None` leaves the reader untouched.
fn entry(removal: bool, reader: &mut Reader) -> Option<ToolEntry> {
    let has = |key: &str| is_filled(reader.peek(key));
    Some(match reader.peek("type")?.as_str()? {
        "tool_definition" if !removal => {
            ToolEntry::Define(Box::new(reader.take("definition", read)?))
        }
        "tool_reference" if has("name") => ToolEntry::Enable(ToolRef::Client {
            name: reader.take("name", filled)?,
            namespace: None,
            syntax: ToolSyntax::Function,
        }),
        "mcp_tool_reference" if has("name") && has("server_name") => {
            ToolEntry::Enable(ToolRef::Builtin {
                tool: BuiltinTool::Mcp,
                server: reader.take("server_name", filled),
                name: reader.take("name", filled),
            })
        }
        "mcp_toolset_reference" if has("server_name") => ToolEntry::Enable(ToolRef::Builtin {
            tool: BuiltinTool::Mcp,
            server: reader.take("server_name", filled),
            name: None,
        }),
        _ => return None,
    })
}

/// Reads a change that a compaction block repeats.
pub(super) fn read_recorded_change(value: Value) -> Result<(ToolChange, Slot), Value> {
    let removal = match value.get("type").and_then(Value::as_str) {
        Some("tool_addition") => false,
        Some("tool_removal") => true,
        _ => return Err(value),
    };
    let Value::Object(object) = value else {
        return Err(value);
    };
    let mut reader = Reader::new(object);
    match reader.take_slot("tool", |tool| read_change(removal, tool)) {
        Some(change) => {
            let _ = reader.take_spelled("type", token);
            Ok((change, Slot::Object(reader.finish())))
        }
        None => Err(reader.into_object().map_or(Value::Null, Value::Object)),
    }
}

/// Reads `tool_choice`, which also says whether calls may run in parallel.
pub(super) fn read_choice(
    reader: &mut Reader,
    tools: &[Tool],
) -> (Option<ToolChoice>, Option<bool>) {
    let Some(choice) = reader.peek("tool_choice") else {
        return (None, None);
    };
    let name = choice.get("name").and_then(Value::as_str);
    let kind = choice.get("type").and_then(Value::as_str);
    let typed = match (kind, name) {
        (Some("auto"), _) => ToolChoice::Auto,
        (Some("any"), _) => ToolChoice::Required,
        (Some("none"), _) => ToolChoice::None,
        (Some("tool"), Some(name)) if !name.is_empty() => ToolChoice::Tool {
            tool: named(name, tools),
        },
        _ => return (None, None),
    };
    let named = matches!(typed, ToolChoice::Tool { .. });
    let serial = reader.object("tool_choice", |choice| {
        let _ = choice.take_spelled("type", token);
        if named {
            let _ = choice.take("name", filled);
        }
        choice.take("disable_parallel_tool_use", boolean)
    });
    (Some(typed), serial.flatten().map(|serial| !serial))
}

/// A choice names tools of the client and of the provider alike.
fn named(name: &str, tools: &[Tool]) -> ToolRef {
    let provided = tools.iter().find_map(|tool| match &tool.spec {
        ToolSpec::Builtin { tool: kind, .. } if tool.name.as_deref() == Some(name) => Some(kind),
        _ => None,
    });
    match provided {
        Some(kind) => ToolRef::Builtin {
            tool: kind.clone(),
            server: None,
            name: Some(name.to_owned()),
        },
        None => ToolRef::Client {
            name: name.to_owned(),
            namespace: None,
            syntax: ToolSyntax::Function,
        },
    }
}

pub(super) fn list(reader: &mut Reader) -> Vec<Tool> {
    reader
        .list("tools", |value| {
            read(value).map(|tool| (tool, Slot::Typed(Spelling::Plain)))
        })
        .unwrap_or_default()
}

/// The native name for calls from code that the provider runs.
pub(super) const PROGRAM: &str = "code_execution_20260120";

/// The search tool that every model has.
const WEB_SEARCH: &str = "web_search_20250305";

/// The tools of a request and what it says about their use.
pub(super) struct Selection {
    pub tools: Vec<Tool>,
    pub choice: Option<ToolChoice>,
    pub parallel: Option<bool>,
}

pub(super) fn write_all(
    selection: Selection,
    layout: &Layout,
    object: &mut Object,
    losses: &mut Losses,
) -> Result<(), Unsupported> {
    let Selection {
        mut tools,
        choice,
        parallel,
    } = selection;
    // The protocol cannot limit a choice to some tools, so the model gets to see only those.
    if let Some(ToolChoice::Allowed { tools: allowed, .. }) = &choice {
        tools.retain(|tool| allowed.iter().any(|reference| refers_to(reference, tool)));
    }
    let mut written = Vec::with_capacity(tools.len());
    for tool in tools {
        written.extend(write(tool, losses));
    }
    let any = !written.is_empty();
    if any {
        object.put("tools", written);
    }
    let mode = match &choice {
        // A choice without tools is an error of the client, which the provider reports.
        Some(_) if !any && !layout.is_typed("tool_choice") => return Ok(()),
        None if parallel == Some(false) && any => "auto",
        None => return Ok(()),
        Some(ToolChoice::Auto | ToolChoice::Validated) => "auto",
        Some(ToolChoice::Required) => "any",
        Some(ToolChoice::None) => "none",
        Some(ToolChoice::Tool { .. }) => "tool",
        Some(ToolChoice::Allowed { mode, .. }) => match mode {
            AllowedMode::Required => "any",
            AllowedMode::Auto | AllowedMode::Validated => "auto",
        },
    };
    let mut native = Map::new();
    native.put("type", mode);
    match choice {
        Some(ToolChoice::Tool { tool }) => native.put("name", name_of(tool)),
        Some(ToolChoice::Validated) => losses.add(Owner::Request, None, "tool_choice"),
        _ => {}
    }
    if mode != "none" || layout.nested("tool_choice").is_some() {
        native.put_some("disable_parallel_tool_use", parallel.map(|yes| !yes));
    }
    object.put("tool_choice", native);
    Ok(())
}

fn name_of(reference: ToolRef) -> String {
    match reference {
        ToolRef::Client { name, .. } | ToolRef::Namespace { name } => name,
        ToolRef::Builtin { tool, name, .. } => name.unwrap_or_else(|| tool.as_str().to_owned()),
    }
}

/// `None` for a tool that the protocol has no form for, which is then listed.
fn write(tool: Tool, losses: &mut Losses) -> Option<Value> {
    let Tool {
        name,
        description,
        spec,
        callers,
        deferred,
        detached,
        cache,
        group: _,
        native,
    } = tool;
    let layout = native
        .and_then(|native| native.into_layout(ORIGIN))
        .unwrap_or_default();
    let mut object = Map::new();
    let mut lose = |path: &str| losses.add(Owner::Tool, None, path);
    match spec {
        ToolSpec::Function {
            parameters,
            output_schema,
            strict,
        } => {
            object.put_some("type", layout.token("type", |kind| kind == "custom"));
            object.put_some("name", name);
            object.put_some("description", description);
            match parameters {
                Some(schema) => object.put("input_schema", schema::json_schema(schema)),
                None if layout.is_empty() => {
                    object.put("input_schema", json!({"type": "object", "properties": {}}))
                }
                None => {}
            }
            object.put_some("strict", strict);
            if output_schema.is_some() {
                lose("output_schema");
            }
        }
        ToolSpec::Builtin {
            tool,
            origin,
            server,
            model,
            search,
            image: _,
            mask: _,
            client_search: _,
        } if origin == ORIGIN || tool == BuiltinTool::WebSearch => {
            let kind = layout.token("type", |kind| builtin_tool(kind) == tool);
            if origin == ORIGIN {
                object.put("type", kind.unwrap_or(tool.as_str()));
                object.put_some("name", name);
            } else {
                object.put("type", WEB_SEARCH);
                object.put("name", tool.as_str());
            }
            object.put_some("description", description);
            object.put_some("mcp_server_name", server);
            object.put_some("model", model);
            if let Some(options) = search {
                let SearchOptions {
                    max_uses,
                    context_size,
                    allowed_domains,
                    blocked_domains,
                    location,
                    ..
                } = *options;
                if context_size.is_some() {
                    lose("search.context_size");
                }
                object.put_some("max_uses", max_uses);
                search::write_domains(allowed_domains, blocked_domains, &mut object);
                object.put_some("user_location", location.map(search::write_location));
            }
        }
        ToolSpec::Builtin { tool, .. } => {
            lose(tool.as_str());
            return None;
        }
        ToolSpec::Custom { .. } => {
            lose("custom");
            return None;
        }
        ToolSpec::Namespace { .. } => {
            lose("namespace");
            return None;
        }
    }
    if detached == Some(true) {
        lose("detached");
    }
    if !callers.is_empty() {
        let mut names = layout.tokens("allowed_callers").collect::<Vec<_>>();
        let callers = callers.into_iter().map(|typed| {
            let known = names.iter().position(|name| caller(name) == Some(typed));
            match (known, typed) {
                (Some(index), _) => names.remove(index),
                (None, ToolCaller::Model) => "direct",
                (None, ToolCaller::Program) => PROGRAM,
            }
        });
        object.put("allowed_callers", callers.collect::<Vec<_>>());
    }
    object.put_some("defer_loading", deferred);
    object.put_some("cache_control", cache.as_ref().map(write_cache_control));
    Some(Value::Object(layout.fill(object)))
}

/// Writes one change, which the protocol gives a block of its own.
pub(super) fn write_change(change: ToolChange, losses: &mut Losses) -> Result<Object, Unsupported> {
    let several = || unsupported("several tool changes at once");
    let ToolChange::Edit { add, remove } = change else {
        return Err(several());
    };
    if add.len() + remove.len() != 1 {
        return Err(several());
    }
    let mut object = Map::new();
    let kind = if remove.is_empty() {
        "tool_addition"
    } else {
        "tool_removal"
    };
    object.put("type", kind);
    for reference in remove {
        object.put("tool", write_reference(reference));
    }
    for entry in add {
        let tool = match entry {
            ToolEntry::Enable(reference) => write_reference(reference),
            ToolEntry::Define(tool) => {
                let definition = write(*tool, losses);
                json!({"type": "tool_definition", "definition": definition})
            }
        };
        object.put("tool", tool);
    }
    Ok(object)
}

fn write_reference(reference: ToolRef) -> Value {
    match reference {
        ToolRef::Builtin {
            tool: BuiltinTool::Mcp,
            server,
            name: Some(name),
        } => json!({"type": "mcp_tool_reference", "server_name": server, "name": name}),
        ToolRef::Builtin {
            tool: BuiltinTool::Mcp,
            server,
            name: None,
        } => json!({"type": "mcp_toolset_reference", "server_name": server}),
        reference => json!({"type": "tool_reference", "name": name_of(reference)}),
    }
}
