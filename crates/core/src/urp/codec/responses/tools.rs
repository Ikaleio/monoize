//! Tool definitions, tool changes and the tool choice.

use super::{ORIGIN, builtin_name, builtin_tool, entry_layout, is_list, media, type_of, typed};
use crate::urp::{
    AllowedMode, BuiltinTool, ConfigUpdate, CustomFormat, ImageGenerationOptions, Layout, Losses,
    Native, Owner, Reader, ResponseFormat, Schema, SearchOptions, Slot, Spelling, Tool, ToolCaller,
    ToolChange, ToolChoice, ToolEntry, ToolRef, ToolSpec, ToolSyntax, Unsupported,
    codec::openai::{reasoning_config, write_reasoning_config},
    codec::value::{
        Object, Parsed, Put, boolean, exactly, filled, is_filled, json_schema, string, token,
    },
    codec::{schema, search},
};
use serde_json::{Map, Value, json};

pub(super) fn read_all(reader: &mut Reader, key: &str) -> Vec<Tool> {
    reader
        .list(key, |value| {
            read(value).map(|tool| (tool, Slot::Typed(Spelling::Plain)))
        })
        .unwrap_or_default()
}

/// The type and the name of a tool, and its other members. A tool of the client needs a name.
fn open(value: Value) -> Result<(String, Option<String>, Reader), Value> {
    let Value::Object(object) = value else {
        return Err(value);
    };
    let kind = type_of(&object).to_owned();
    let of_client = matches!(kind.as_str(), "function" | "custom" | "namespace");
    if kind.is_empty() || (of_client && !is_filled(object.get("name"))) {
        return Err(Value::Object(object));
    }
    let mut reader = Reader::new(object);
    let _ = reader.take_spelled("type", token);
    let name = reader.take("name", filled);
    Ok((kind, name, reader))
}

fn read(value: Value) -> Parsed<Tool> {
    let (kind, name, mut reader) = open(value)?;
    let description = reader.take("description", string);
    let spec = match kind.as_str() {
        "function" => ToolSpec::Function {
            parameters: reader.take("parameters", json_schema),
            output_schema: reader.take("output_schema", json_schema),
            strict: reader.take("strict", boolean),
        },
        "custom" => ToolSpec::Custom {
            format: reader.take_slot("format", custom_format),
        },
        "namespace" => ToolSpec::Namespace {
            tools: read_all(&mut reader, "tools"),
        },
        kind => ToolSpec::Builtin {
            tool: builtin_tool(kind),
            origin: ORIGIN,
            server: reader.take("server_label", filled),
            model: reader.take("model", filled),
            search: match builtin_tool(kind) {
                BuiltinTool::WebSearch => search_options(&mut reader),
                _ => None,
            },
            image: image_options(&mut reader),
            mask: reader.take_slot("input_image_mask", media::read_mask),
            client_search: (kind == "tool_search"
                && reader.take("execution", exactly("client")).is_some())
            .then(|| {
                Box::new(crate::urp::ClientSearch {
                    parameters: reader.take("parameters", json_schema),
                })
            }),
        },
    };
    Ok(Tool {
        name,
        description,
        spec,
        callers: callers(&mut reader),
        deferred: reader.take("defer_loading", boolean),
        detached: reader.take("async", boolean),
        cache: None,
        group: None,
        native: Some(Native::new(ORIGIN, reader.finish())),
    })
}

fn custom_format(value: Value) -> Result<(CustomFormat, Slot), Value> {
    let kind = value.get("type").and_then(Value::as_str);
    let grammar = kind == Some("grammar")
        && is_filled(value.get("syntax"))
        && value.get("definition").is_some_and(Value::is_string);
    let text = kind == Some("text");
    let mut reader = match value {
        Value::Object(object) if grammar || text => Reader::new(object),
        other => return Err(other),
    };
    let format = if grammar {
        let _ = reader.take("type", exactly("grammar"));
        CustomFormat::Grammar {
            syntax: reader.take("syntax", filled).unwrap_or_default(),
            definition: reader.take("definition", string).unwrap_or_default(),
        }
    } else {
        let _ = reader.take("type", exactly("text"));
        CustomFormat::Text
    };
    Ok((format, Slot::Object(reader.finish())))
}

fn search_options(reader: &mut Reader) -> Option<Box<SearchOptions>> {
    let mut options = SearchOptions {
        external_web_access: reader.take("external_web_access", boolean),
        indexed_web_access: reader.take("indexed_web_access", boolean),
        context_size: reader.take("search_context_size", filled),
        location: search::read_location(reader),
        ..SearchOptions::default()
    };
    reader.group("filters", |filters| {
        search::read_domains(filters, &mut options)
    });
    (options != SearchOptions::default()).then(|| Box::new(options))
}

/// Reads the options of an image tool. One with an unexpected value stays in the layout.
fn image_options(reader: &mut Reader) -> Option<Box<ImageGenerationOptions>> {
    let mut known = Map::new();
    for key in ImageGenerationOptions::KEYS {
        let value = reader.take(key, |value| {
            let alone = json!({key: value});
            let same = serde_json::from_value::<ImageGenerationOptions>(alone.clone())
                .is_ok_and(|options| Value::Object(options.to_object()) == alone);
            if same { Ok(value) } else { Err(value) }
        });
        known.extend(value.map(|value| (key.to_owned(), value)));
    }
    if known.is_empty() {
        return None;
    }
    serde_json::from_value(Value::Object(known)).ok()
}

fn caller(name: &str) -> Option<ToolCaller> {
    match name {
        "direct" => Some(ToolCaller::Model),
        "programmatic" => Some(ToolCaller::Program),
        _ => None,
    }
}

fn callers(reader: &mut Reader) -> Vec<ToolCaller> {
    let is_known = |name: &Value| name.as_str().and_then(caller).is_some();
    reader
        .take("allowed_callers", |value| match value.as_array() {
            Some(names) if !names.is_empty() && names.iter().all(is_known) => Ok(names
                .iter()
                .filter_map(|name| caller(name.as_str()?))
                .collect()),
            _ => Err(value),
        })
        .unwrap_or_default()
}

/// Reads a `configuration_update` or an `additional_tools` item. `None` leaves the reader
/// untouched.
pub(super) fn read_update(name: &str, reader: &mut Reader) -> Option<ConfigUpdate> {
    if name == "additional_tools" {
        let add = reader.list("tools", |value| {
            read(value).map(|tool| {
                (
                    ToolEntry::Define(Box::new(tool)),
                    Slot::Typed(Spelling::Plain),
                )
            })
        })?;
        let remove = Vec::new();
        return Some(ConfigUpdate {
            tools: Some(ToolChange::Edit { add, remove }),
            ..ConfigUpdate::default()
        });
    }
    Some(ConfigUpdate {
        tools: read_change(reader),
        reasoning: reader.object("reasoning", reasoning_config),
        response_format: reader.group("text", read_format).flatten(),
        turn_only: false,
    })
}

fn read_change(reader: &mut Reader) -> Option<ToolChange> {
    let change = reader.peek("tools")?.as_object()?;
    let replaces = change.contains_key("replace");
    if change.is_empty() || !change.values().all(Value::is_array) || (replaces && change.len() > 1)
    {
        return None;
    }
    reader.object("tools", |change| {
        if replaces {
            return ToolChange::Replace {
                tools: change.list("replace", entry).unwrap_or_default(),
            };
        }
        ToolChange::Edit {
            add: change.list("add", entry).unwrap_or_default(),
            remove: change.list("remove", reference).unwrap_or_default(),
        }
    })
}

fn entry(value: Value) -> Result<(ToolEntry, Slot), Value> {
    let Value::Object(object) = value else {
        return Err(value);
    };
    let mut reader = Reader::new(object);
    let entry = match reader.take("definition", read) {
        Some(tool) => Some(ToolEntry::Define(Box::new(tool))),
        None => reader
            .take_slot("reference", reference)
            .map(ToolEntry::Enable),
    };
    match entry {
        Some(entry) => Ok((entry, Slot::Object(reader.finish()))),
        None => Err(reader.into_object().map_or(Value::Null, Value::Object)),
    }
}

fn reference(value: Value) -> Result<(ToolRef, Slot), Value> {
    let (kind, name, mut reader) = open(value)?;
    let reference = match (kind.as_str(), name) {
        ("namespace", Some(name)) => ToolRef::Namespace { name },
        ("function" | "custom", Some(name)) => ToolRef::Client {
            name,
            namespace: reader.take("namespace", filled),
            syntax: match kind.as_str() {
                "custom" => ToolSyntax::Custom,
                _ => ToolSyntax::Function,
            },
        },
        (kind, name) => ToolRef::Builtin {
            tool: builtin_tool(kind),
            server: reader.take("server_label", filled),
            name,
        },
    };
    Ok((reference, Slot::Object(reader.finish())))
}

pub(super) fn read_choice(reader: &mut Reader) -> Option<ToolChoice> {
    reader.take_slot("tool_choice", |value| {
        let mode = match value.as_str() {
            Some("auto") => ToolChoice::Auto,
            Some("none") => ToolChoice::None,
            Some("required") => ToolChoice::Required,
            Some(_) => return Err(value),
            None if value
                .get("type")
                .is_some_and(|kind| kind == "allowed_tools") =>
            {
                return read_allowed(value);
            }
            None => {
                return reference(value).map(|(tool, slot)| (ToolChoice::Tool { tool }, slot));
            }
        };
        Ok((mode, Slot::Typed(Spelling::Plain)))
    })
}

fn read_allowed(value: Value) -> Result<(ToolChoice, Slot), Value> {
    let mode = match value.get("mode").and_then(Value::as_str) {
        Some("auto") => AllowedMode::Auto,
        Some("required") => AllowedMode::Required,
        _ => return Err(value),
    };
    let mut reader = match value {
        Value::Object(object) if is_list(object.get("tools")) => Reader::new(object),
        other => return Err(other),
    };
    let _ = reader.take("type", exactly("allowed_tools"));
    let _ = reader.take("mode", string);
    let tools = reader.list("tools", reference).unwrap_or_default();
    Ok((
        ToolChoice::Allowed { mode, tools },
        Slot::Object(reader.finish()),
    ))
}

/// Reads `text.format`.
pub(super) fn read_format(text: &mut Reader) -> Option<ResponseFormat> {
    let format = text.peek("format")?;
    let kind = format.get("type")?.as_str()?.to_owned();
    let schema = format.get("schema").is_some_and(Value::is_object);
    if !matches!(kind.as_str(), "text" | "json_object") && !(kind == "json_schema" && schema) {
        return None;
    }
    text.object("format", |format| {
        let _ = format.take("type", string);
        match kind.as_str() {
            "text" => ResponseFormat::Text,
            "json_object" => ResponseFormat::JsonObject,
            _ => ResponseFormat::JsonSchema {
                name: format.take("name", filled),
                description: format.take("description", string),
                schema: format.take("schema", json_schema).unwrap_or(Schema {
                    dialect: Default::default(),
                    value: Value::Null,
                }),
                strict: format.take("strict", boolean),
            },
        }
    })
}

pub(super) fn write_format(format: ResponseFormat, native: bool) -> Object {
    match format {
        ResponseFormat::Text => typed("text"),
        ResponseFormat::JsonObject => typed("json_object"),
        ResponseFormat::JsonSchema {
            name,
            description,
            schema,
            strict,
        } => {
            let mut object = typed("json_schema");
            // A protocol without names for schemas holds every answer to them.
            let unnamed = name.is_none() && !native;
            let strict = strict.or(unnamed.then_some(true));
            object.put_some("name", name.or(unnamed.then(|| "response".to_owned())));
            object.put_some("description", description);
            object.put("schema", schema::json_schema(schema));
            object.put_some("strict", strict);
            object
        }
    }
}

pub(super) fn write_all(tools: Vec<Tool>, losses: &mut Losses) -> Result<Vec<Value>, Unsupported> {
    let mut written = Vec::with_capacity(tools.len());
    for tool in tools {
        written.extend(write(tool, losses)?);
    }
    Ok(written)
}

/// `None` for a tool that the protocol has no form for, which is then listed.
fn write(tool: Tool, losses: &mut Losses) -> Result<Option<Value>, Unsupported> {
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
    let layout = native.and_then(|native| native.into_layout(ORIGIN));
    let native = layout.is_some();
    let layout = layout.unwrap_or_default();
    if cache.is_some() {
        losses.add(Owner::Tool, None, "cache");
    }
    let mut object = match spec {
        ToolSpec::Function {
            parameters,
            output_schema,
            strict,
        } => {
            let mut object = typed("function");
            match parameters {
                Some(schema) => object.put("parameters", schema::json_schema(schema)),
                None if !native => {
                    object.put("parameters", json!({"type": "object", "properties": {}}))
                }
                None => {}
            }
            object.put_some("output_schema", output_schema.map(schema::json_schema));
            // Without the member, this protocol holds arguments to the schema and others do not.
            object.put_some("strict", strict.or((!native).then_some(false)));
            object
        }
        ToolSpec::Custom { format } => {
            let mut object = typed("custom");
            object.put_some("format", format.map(write_custom_format));
            object
        }
        ToolSpec::Namespace { tools } => {
            let mut object = typed("namespace");
            object.put("tools", write_all(tools, losses)?);
            object
        }
        ToolSpec::Builtin {
            tool,
            origin,
            server,
            model,
            search,
            image,
            mask,
            client_search,
        } => {
            if origin != ORIGIN && tool != BuiltinTool::WebSearch {
                losses.add(Owner::Tool, None, tool.as_str());
                return Ok(None);
            }
            let kind = layout.token("type", |kind| builtin_tool(kind) == tool);
            let mut object = typed(kind.unwrap_or(builtin_name(&tool)));
            object.put_some("server_label", server);
            object.put_some("model", model);
            if let Some(search) = client_search {
                object.put("execution", "client");
                object.put_some("parameters", search.parameters.map(schema::json_schema));
            }
            if let Some(search) = search {
                write_search(*search, &mut object);
            }
            if let Some(image) = image {
                object.extend(match native {
                    true => image.to_object(),
                    false => image.openai_fields(),
                });
            }
            let mask = mask.map(|mask| media::write_mask(*mask, native));
            object.put_some("input_image_mask", mask.transpose()?);
            object
        }
    };
    if native || object.get("type").is_none_or(|kind| kind != "web_search") {
        object.put_some("name", name);
    }
    object.put_some("description", description);
    if !callers.is_empty() {
        let names = callers.into_iter().map(|caller| match caller {
            ToolCaller::Model => "direct",
            ToolCaller::Program => "programmatic",
        });
        object.put("allowed_callers", names.collect::<Vec<_>>());
    }
    object.put_some("defer_loading", deferred);
    object.put_some("async", detached);
    Ok(Some(Value::Object(layout.fill(object))))
}

fn write_search(options: SearchOptions, object: &mut Object) {
    let SearchOptions {
        max_uses: _, // Applied to the whole request when search is its only hosted tool.
        external_web_access,
        indexed_web_access,
        context_size,
        allowed_domains,
        blocked_domains,
        location,
    } = options;
    object.put_some("external_web_access", external_web_access);
    object.put_some("indexed_web_access", indexed_web_access);
    object.put_some("search_context_size", context_size);
    object.put_some("user_location", location.map(search::write_location));
    let mut filters = Map::new();
    search::write_domains(allowed_domains, blocked_domains, &mut filters);
    if !filters.is_empty() {
        object.put("filters", filters);
    }
}

fn write_custom_format(format: CustomFormat) -> Object {
    match format {
        CustomFormat::Text => typed("text"),
        CustomFormat::Grammar { syntax, definition } => {
            let mut object = typed("grammar");
            object.put("syntax", syntax);
            object.put("definition", definition);
            object
        }
    }
}

/// Writes a tool change into an update item, whose layout is `layout`.
pub(super) fn write_update(
    update: ConfigUpdate,
    layout: &Layout,
    losses: &mut Losses,
) -> Result<Object, Unsupported> {
    let ConfigUpdate {
        tools,
        reasoning,
        response_format,
        turn_only,
    } = update;
    let added_only = reasoning.is_none()
        && response_format.is_none()
        && matches!(&tools, Some(ToolChange::Edit { add, remove })
            if remove.is_empty() && add.iter().all(|entry| matches!(entry, ToolEntry::Define(_))));
    if added_only
        && (layout.is_empty()
            || layout
                .token("type", |kind| kind == "additional_tools")
                .is_some())
        && let Some(ToolChange::Edit { add, .. }) = tools
    {
        let mut object = typed("additional_tools");
        let tools = add.into_iter().filter_map(|entry| match entry {
            ToolEntry::Define(tool) => Some(*tool),
            ToolEntry::Enable(_) => None,
        });
        object.put("tools", write_all(tools.collect(), losses)?);
        return Ok(object);
    }
    if turn_only {
        losses.add(Owner::Node, None, "turn_only");
    }
    let mut object = typed("configuration_update");
    if let Some(change) = tools {
        object.put(
            "tools",
            write_change(change, layout.nested("tools"), losses)?,
        );
    }
    object.put_some("reasoning", reasoning.as_ref().map(write_reasoning_config));
    if let Some(format) = response_format {
        object.put(
            "text",
            json!({"format": write_format(format, layout.nested("text").is_some())}),
        );
    }
    Ok(object)
}

fn write_change(
    change: ToolChange,
    layout: Option<&Layout>,
    losses: &mut Losses,
) -> Result<Object, Unsupported> {
    let mut object = Map::new();
    let mut entries = |key: &str, entries: Vec<ToolEntry>| {
        let mut written = Vec::with_capacity(entries.len());
        for (index, entry) in entries.into_iter().enumerate() {
            written.push(match entry {
                ToolEntry::Define(tool) => match write(*tool, losses)? {
                    Some(tool) => json!({"definition": tool}),
                    None => continue,
                },
                ToolEntry::Enable(tool) => {
                    let layout = entry_layout(layout, key, index)
                        .and_then(|entry| entry.nested("reference"));
                    json!({"reference": write_reference(tool, layout)})
                }
            });
        }
        Ok(written)
    };
    match change {
        ToolChange::Replace { tools } => object.put("replace", entries("replace", tools)?),
        ToolChange::Edit { add, remove } => {
            if !add.is_empty() {
                object.put("add", entries("add", add)?);
            }
            if !remove.is_empty() {
                object.put("remove", write_references(remove, layout, "remove"));
            }
        }
    }
    Ok(object)
}

/// `key` names the list in the layout.
fn write_references(tools: Vec<ToolRef>, layout: Option<&Layout>, key: &str) -> Vec<Value> {
    let write =
        |(index, tool)| Value::Object(write_reference(tool, entry_layout(layout, key, index)));
    tools.into_iter().enumerate().map(write).collect()
}

fn write_reference(tool: ToolRef, layout: Option<&Layout>) -> Object {
    match tool {
        ToolRef::Client {
            name,
            namespace,
            syntax,
        } => {
            let mut object = typed(match syntax {
                ToolSyntax::Function => "function",
                ToolSyntax::Custom => "custom",
            });
            object.put("name", name);
            object.put_some("namespace", namespace);
            object
        }
        ToolRef::Namespace { name } => {
            let mut object = typed("namespace");
            object.put("name", name);
            object
        }
        ToolRef::Builtin { tool, server, name } => {
            let kind =
                layout.and_then(|layout| layout.token("type", |kind| builtin_tool(kind) == tool));
            let mut object = typed(kind.unwrap_or(builtin_name(&tool)));
            object.put_some("server_label", server);
            object.put_some("name", name);
            object
        }
    }
}

pub(super) fn write_choice(choice: ToolChoice, layout: &Layout, losses: &mut Losses) -> Value {
    let layout = layout.nested("tool_choice");
    let mut unchecked = || losses.add(Owner::Request, None, "tool_choice");
    match choice {
        ToolChoice::Auto => "auto".into(),
        ToolChoice::None => "none".into(),
        ToolChoice::Required => "required".into(),
        ToolChoice::Validated => {
            unchecked();
            "auto".into()
        }
        ToolChoice::Tool { tool } => write_reference(tool, layout).into(),
        ToolChoice::Allowed { mode, tools } => {
            let mut object = typed("allowed_tools");
            let mode = match mode {
                AllowedMode::Auto => "auto",
                AllowedMode::Required => "required",
                AllowedMode::Validated => {
                    unchecked();
                    "auto"
                }
            };
            object.put("mode", mode);
            object.put("tools", write_references(tools, layout, "tools"));
            object.into()
        }
    }
}
