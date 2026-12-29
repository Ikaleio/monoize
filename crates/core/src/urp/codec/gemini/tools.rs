//! Tool definitions and the tool choice.
//!
//! One native entry can declare several tools: a list of functions, a list of MCP servers, and
//! provider tools under names of their own. The layout of a tool is an object with the single
//! member that declared it, such as `{"googleSearch": {…}}`.

use super::names::{ProtoNames, fill, snake_case};
use super::{ORIGIN, builtin_tool, generation};
use crate::urp::{
    AllowedMode, BuiltinTool, Layout, Losses, Native, Owner, Reader, Schema, SchemaDialect,
    SearchOptions, Slot, Spelling, Tool, ToolChoice, ToolRef, ToolSpec, ToolSyntax,
    codec::value::{Object, Put, filled, is_filled, json_schema, string, strings, token},
};
use serde_json::{Map, Value, json};
use std::borrow::Cow;

const FUNCTIONS: &str = "functionDeclarations";
const SERVERS: &str = "mcpServers";
const SEARCH: &str = "googleSearch";

pub(super) fn list(reader: &mut Reader) -> Vec<Tool> {
    let mut tools = Vec::new();
    let mut group = 0;
    reader.list("tools", |value| match value {
        Value::Object(entry) if !entry.is_empty() => {
            let start = tools.len();
            for (key, value) in entry {
                read_member(key, value, &mut tools);
            }
            if tools.len() - start > 1 {
                for tool in &mut tools[start..] {
                    tool.group = Some(group);
                }
            }
            group += 1;
            Ok(((), Slot::Typed(Spelling::Plain)))
        }
        other => Err(other),
    });
    tools
}

fn read_member(key: String, value: Value, tools: &mut Vec<Tool>) {
    let read: fn(&mut Reader) -> Tool = match snake_case(&key).as_ref() {
        "function_declarations" => function,
        "mcp_servers" => server,
        _ => return tools.push(provided(key, value)),
    };
    let named = |item: &Value| is_filled(item.get("name"));
    match value {
        Value::Array(items) if !items.is_empty() && items.iter().all(named) => {
            for item in items {
                let mut member = Reader::new(Map::from_iter([(key.clone(), item)]));
                if let Some(mut tool) = member.group(&key, read) {
                    tool.native = Some(Native::new(ORIGIN, member.finish()));
                    tools.push(tool);
                }
            }
        }
        other => tools.push(provided(key, other)),
    }
}

/// A tool of the provider. Its configuration stays in the layout.
fn provided(key: String, value: Value) -> Tool {
    let tool = builtin_tool(&key);
    let mut member = Reader::new(Map::from_iter([(key.clone(), value)]));
    let blocked = member.group(&key, |config| {
        config.take_spelled(&config.name("excludeDomains"), strings)
    });
    let blocked_domains = blocked.flatten().unwrap_or_default();
    let search = (!blocked_domains.is_empty()).then(|| SearchOptions {
        blocked_domains,
        ..SearchOptions::default()
    });
    Tool {
        native: Some(Native::new(ORIGIN, member.finish())),
        ..define(ToolSpec::Builtin {
            tool,
            origin: ORIGIN,
            server: None,
            model: None,
            search: search.map(Box::new),
            image: None,
            mask: None,
            client_search: None,
        })
    }
}

fn define(spec: ToolSpec) -> Tool {
    Tool {
        name: None,
        description: None,
        spec,
        callers: Vec::new(),
        deferred: None,
        detached: None,
        cache: None,
        group: None,
        native: None,
    }
}

fn server(server: &mut Reader) -> Tool {
    define(ToolSpec::Builtin {
        tool: BuiltinTool::Mcp,
        origin: ORIGIN,
        server: server.take("name", filled),
        model: None,
        search: None,
        image: None,
        mask: None,
        client_search: None,
    })
}

fn function(function: &mut Reader) -> Tool {
    let parameters = function.take(&function.name("parametersJsonSchema"), json_schema);
    let output = function.take(&function.name("responseJsonSchema"), json_schema);
    let spec = ToolSpec::Function {
        parameters: parameters.or_else(|| function.take("parameters", generation::open_api)),
        output_schema: output.or_else(|| function.take("response", generation::open_api)),
        strict: None,
    };
    Tool {
        name: function.take("name", filled),
        description: function.take("description", string),
        detached: function.take("behavior", |value| match value.as_str() {
            Some("NON_BLOCKING") => Ok(true),
            Some("BLOCKING") => Ok(false),
            _ => Err(value),
        }),
        ..define(spec)
    }
}

/// Which native entry a tool goes into.
#[derive(PartialEq, Eq, Clone, Copy)]
enum Entry {
    /// An entry of the client that declared several tools.
    Group(u32),
    Own,
    /// The entry for all functions of another protocol.
    Imported,
}

pub(super) fn write(tools: Vec<Tool>, losses: &mut Losses) -> Vec<Value> {
    let mut entries: Vec<(Entry, Object)> = Vec::new();
    for tool in tools {
        let native = tool.native.as_ref();
        let entry = match (native.and_then(|native| native.layout(ORIGIN)), tool.group) {
            (Some(_), Some(group)) => Entry::Group(group),
            (None, _) if matches!(tool.spec, ToolSpec::Function { .. }) => Entry::Imported,
            _ => Entry::Own,
        };
        let Some((key, value)) = write_tool(tool, losses) else {
            continue;
        };
        let known = entries.iter().position(|(known, members)| {
            // Two tools of another protocol can become the same one here.
            (*known == entry && entry != Entry::Own) || members.get(&key) == Some(&value)
        });
        let place = known.unwrap_or_else(|| {
            entries.push((entry, Map::new()));
            entries.len() - 1
        });
        let members = &mut entries[place].1;
        let listed = matches!(
            snake_case(&key).as_ref(),
            "function_declarations" | "mcp_servers"
        );
        if !(listed && value.is_object()) {
            members.insert(key, value);
        } else if let Value::Array(list) = members.entry(key).or_insert_with(|| json!([])) {
            list.push(value);
        }
    }
    let entries = entries.into_iter().map(|(_, entry)| Value::Object(entry));
    entries.collect()
}

/// The member that declares the tool. `None` for a tool that the protocol has no form for, which
/// is then listed.
fn write_tool(tool: Tool, losses: &mut Losses) -> Option<(String, Value)> {
    let Tool {
        name,
        description,
        spec,
        callers,
        deferred,
        detached,
        // The request encoder already listed it.
        cache: _,
        group: _,
        native,
    } = tool;
    let layout = native.and_then(|native| native.into_layout(ORIGIN));
    let native = layout.is_some();
    let layout = layout.unwrap_or_default();
    let mut lose = |path: &str| losses.add(Owner::Tool, None, path);
    let mut object = Map::new();
    let key: Cow<'_, str> = match spec {
        ToolSpec::Function {
            parameters,
            output_schema,
            strict,
        } => {
            object.put_some("name", name);
            // The provider requires a description.
            object.put_some("description", description.or((!native).then(String::new)));
            for (schema, open_api, json) in [
                (parameters, "parameters", "parametersJsonSchema"),
                (output_schema, "response", "responseJsonSchema"),
            ] {
                if let Some(Schema { dialect, value }) = schema {
                    let key = match dialect {
                        SchemaDialect::OpenApi => open_api,
                        SchemaDialect::JsonSchema => json,
                    };
                    object.put(key, value);
                }
            }
            match detached {
                Some(detached) if native => object.put(
                    "behavior",
                    if detached { "NON_BLOCKING" } else { "BLOCKING" },
                ),
                Some(true) => lose("detached"),
                _ => {}
            }
            if strict == Some(true) {
                lose("strict");
            }
            layout.name(FUNCTIONS)
        }
        ToolSpec::Builtin {
            tool,
            server,
            search,
            origin: _,
            model: _,
            image: _,
            mask: _,
            client_search: _,
        } if native || tool == BuiltinTool::WebSearch => {
            object.put_some("name", server);
            if let Some(options) = search {
                write_search(*options, native, &mut object, &mut lose);
            }
            return Some(declare(&tool, layout, object));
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
    };
    if !callers.is_empty() {
        lose("callers");
    }
    if deferred == Some(true) {
        lose("deferred");
    }
    let typed = Map::from_iter([(key.into_owned(), Value::Object(object))]);
    fill(layout, typed).into_iter().next()
}

fn write_search(
    options: SearchOptions,
    native: bool,
    object: &mut Object,
    lose: &mut impl FnMut(&str),
) {
    let SearchOptions {
        max_uses,
        context_size,
        allowed_domains,
        mut blocked_domains,
        location,
        ..
    } = options;
    // Only the endpoints of the enterprise platform accept the member.
    if native && !blocked_domains.is_empty() {
        object.put("excludeDomains", std::mem::take(&mut blocked_domains));
    }
    for (lost, path) in [
        (max_uses.is_some(), "search.max_uses"),
        (context_size.is_some(), "search.context_size"),
        (!allowed_domains.is_empty(), "search.allowed_domains"),
        (!blocked_domains.is_empty(), "search.blocked_domains"),
        (location.is_some(), "search.location"),
    ] {
        if lost {
            lose(path);
        }
    }
}

/// Puts the typed members of a provider tool under the name that the client used for it, as long
/// as that one still names the tool.
fn declare(tool: &BuiltinTool, layout: Layout, typed: Object) -> (String, Value) {
    let (key, member) = layout
        .fill(Map::new())
        .into_iter()
        .next()
        .unwrap_or_else(|| (String::new(), json!({})));
    let key = match tool {
        tool if builtin_tool(&key) == *tool => key,
        BuiltinTool::WebSearch => SEARCH.to_owned(),
        BuiltinTool::Mcp => SERVERS.to_owned(),
        tool => tool.as_str().to_owned(),
    };
    match member {
        Value::Object(mut member) => {
            member.extend(typed);
            (key, Value::Object(member))
        }
        other => (key, other),
    }
}

/// Reads the mode of function calls. A list of names without a mode stays in the layout.
pub(super) fn read_choice(reader: &mut Reader) -> Option<ToolChoice> {
    reader
        .group(&reader.name("toolConfig"), |config| {
            config.group(&config.name("functionCallingConfig"), read_mode)
        })
        .flatten()
        .flatten()
}

fn mode(native: &str) -> Option<ToolChoice> {
    Some(match native {
        "NONE" => ToolChoice::None,
        "AUTO" => ToolChoice::Auto,
        "ANY" => ToolChoice::Required,
        "VALIDATED" => ToolChoice::Validated,
        _ => return None,
    })
}

fn read_mode(calling: &mut Reader) -> Option<ToolChoice> {
    let choice = calling.take_spelled("mode", |value| match value.as_str().and_then(mode) {
        Some(choice) => token(value).map(|(_, spelling)| (choice, spelling)),
        None => Err(value),
    })?;
    let mode = match choice {
        ToolChoice::Auto => AllowedMode::Auto,
        ToolChoice::Required => AllowedMode::Required,
        ToolChoice::Validated => AllowedMode::Validated,
        other => return Some(other),
    };
    let key = calling.name("allowedFunctionNames");
    let named = |name: &Value| is_filled(Some(name));
    let names = calling.peek(&key).and_then(Value::as_array);
    if !names.is_some_and(|names| !names.is_empty() && names.iter().all(named)) {
        return Some(choice);
    }
    let names = calling.take_spelled(&key, strings).unwrap_or_default();
    let mut tools: Vec<ToolRef> = names.into_iter().map(client).collect();
    Some(match (mode, tools.len()) {
        (AllowedMode::Required, 1) => ToolChoice::Tool {
            tool: tools.remove(0),
        },
        _ => ToolChoice::Allowed { mode, tools },
    })
}

fn client(name: String) -> ToolRef {
    ToolRef::Client {
        name,
        namespace: None,
        syntax: ToolSyntax::Function,
    }
}

/// Writes the `toolConfig`. `layout` is that of the request, and `functions` tells whether it
/// declares any.
pub(super) fn write_choice(
    choice: Option<ToolChoice>,
    layout: &Layout,
    functions: bool,
    losses: &mut Losses,
) -> Option<Object> {
    let choice = choice?;
    let config = layout.nested(&layout.name("toolConfig"));
    let calling = config.and_then(|config| config.nested(&config.name("functionCallingConfig")));
    // The mode is about functions only.
    if !functions && calling.is_none() {
        return None;
    }
    let (default, tools) = match choice {
        ToolChoice::Auto => ("AUTO", Vec::new()),
        ToolChoice::None => ("NONE", Vec::new()),
        ToolChoice::Required => ("ANY", Vec::new()),
        ToolChoice::Validated => ("VALIDATED", Vec::new()),
        ToolChoice::Tool { tool } => ("ANY", vec![tool]),
        ToolChoice::Allowed { mode, tools } => {
            let auto = calling.and_then(|calling| calling.token("mode", |name| name == "AUTO"));
            let mode = match mode {
                AllowedMode::Required => "ANY",
                AllowedMode::Validated => "VALIDATED",
                // The provider ignores the names in this mode.
                AllowedMode::Auto => auto.unwrap_or("VALIDATED"),
            };
            (mode, tools)
        }
    };
    let mut names = Vec::with_capacity(tools.len());
    for tool in tools {
        match tool {
            ToolRef::Client { name, .. } => names.push(name),
            ToolRef::Namespace { .. } | ToolRef::Builtin { .. } => {
                losses.add(Owner::Request, None, "tool_choice");
                if default == "ANY" && names.is_empty() {
                    return None;
                }
            }
        }
    }
    let mut calling = Map::new();
    calling.put("mode", default);
    if !names.is_empty() {
        calling.put("allowedFunctionNames", names);
    }
    Some(Map::from_iter([(
        "functionCallingConfig".to_owned(),
        Value::Object(calling),
    )]))
}
