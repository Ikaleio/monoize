//! Tool definitions and the tool choice.

use super::{BREAKPOINT, CACHE_CONTROL, Form, ORIGIN, builtin_tool, marker, unsupported};
use crate::urp::{
    AllowedMode, BuiltinTool, CacheBreakpoint, ChatDialect, CustomFormat, Layout, Losses, Native,
    Owner, Reader, SearchOptions, Slot, Spelling, Target, Tool, ToolChoice, ToolRef, ToolSpec,
    ToolSyntax, Unsupported,
    codec::value::{Object, Parsed, Put, boolean, filled, is_filled, json_schema, string, token},
    codec::{schema, search},
};
use serde_json::{Map, Value, json};

pub(super) const SEARCH: &str = "web_search_options";

/// Reads `tools`, also those that a message adds.
pub(super) fn list(reader: &mut Reader) -> Vec<Tool> {
    let filled = |tools: &Value| tools.as_array().is_some_and(|tools| !tools.is_empty());
    let mut read_list = |key: &str, read: fn(Value) -> Parsed<Tool>| {
        if !reader.peek(key).is_some_and(filled) {
            return None;
        }
        reader.list(key, |value| {
            read(value).map(|tool| (tool, Slot::Typed(Spelling::Plain)))
        })
    };
    let mut tools = read_list("tools", read).unwrap_or_default();
    tools.extend(read_list("functions", read_function).unwrap_or_default());
    tools
}

fn tool(name: Option<String>, description: Option<String>, spec: ToolSpec) -> Tool {
    Tool {
        name,
        description,
        spec,
        callers: Vec::new(),
        deferred: None,
        detached: None,
        cache: None,
        group: None,
        native: None,
    }
}

fn read(value: Value) -> Parsed<Tool> {
    let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
    let named = |key: &str| {
        value
            .get(key)
            .is_some_and(|inner| is_filled(inner.get("name")))
    };
    let read: fn(&str, &mut Reader) -> Option<Tool> = match kind {
        "function" if named("function") => |_, reader| reader.object("function", function),
        "custom" if named("custom") => |_, reader| reader.object("custom", custom),
        "function" | "custom" | "" => return Err(value),
        _ => |kind, reader| Some(builtin(kind, reader)),
    };
    let kind = kind.to_owned();
    let Value::Object(object) = value else {
        return Err(value);
    };
    let mut reader = Reader::new(object);
    let Some(mut tool) = read(&kind, &mut reader) else {
        return Err(reader.into_object().map_or(Value::Null, Value::Object));
    };
    let _ = reader.take_spelled("type", token);
    tool.deferred = reader.take("defer_loading", boolean);
    tool.cache = tool.cache.or_else(|| marker(&mut reader));
    tool.native = Some(Native::new(ORIGIN, reader.finish()));
    Ok(tool)
}

fn function(reader: &mut Reader) -> Tool {
    let name = reader.take("name", filled);
    let description = reader.take("description", string);
    let spec = ToolSpec::Function {
        parameters: reader.take("parameters", json_schema),
        output_schema: None,
        strict: reader.take("strict", boolean),
    };
    let mut tool = tool(name, description, spec);
    tool.cache = marker(reader);
    tool
}

/// An entry of `functions`, which old clients send instead of `tools`.
fn read_function(value: Value) -> Parsed<Tool> {
    match value {
        Value::Object(object) if is_filled(object.get("name")) => {
            let mut reader = Reader::new(object);
            let mut tool = function(&mut reader);
            tool.native = Some(Native::new(ORIGIN, reader.finish()));
            Ok(tool)
        }
        other => Err(other),
    }
}

fn custom(reader: &mut Reader) -> Tool {
    let name = reader.take("name", filled);
    let description = reader.take("description", string);
    let format = reader.peek("format").and_then(|format| {
        let grammar = format.get("grammar");
        let known = |key: &str| grammar.is_some_and(|g| g.get(key).is_some_and(Value::is_string));
        match format.get("type")?.as_str()? {
            "text" => Some(false),
            "grammar" if known("syntax") && known("definition") => Some(true),
            _ => None,
        }
    });
    let format = format.and_then(|grammar| {
        reader.object("format", |format| {
            let _ = format.take_spelled("type", token);
            if !grammar {
                return CustomFormat::Text;
            }
            let read = format.object("grammar", |grammar| {
                (
                    grammar.take("syntax", string),
                    grammar.take("definition", string),
                )
            });
            let (syntax, definition) = read.unwrap_or_default();
            CustomFormat::Grammar {
                syntax: syntax.unwrap_or_default(),
                definition: definition.unwrap_or_default(),
            }
        })
    });
    let mut tool = tool(name, description, ToolSpec::Custom { format });
    tool.cache = marker(reader);
    tool
}

fn builtin(kind: &str, reader: &mut Reader) -> Tool {
    let name = reader.take("name", filled);
    let description = reader.take("description", string);
    let options = reader.group("parameters", |parameters| {
        let mut options = SearchOptions::default();
        search::read_domains(parameters, &mut options);
        (parameters.take("model", filled), options)
    });
    let (model, options) = options.unwrap_or_default();
    let spec = ToolSpec::Builtin {
        tool: builtin_tool(kind),
        origin: ORIGIN,
        server: None,
        model,
        search: (options != SearchOptions::default()).then(|| Box::new(options)),
        image: None,
        mask: None,
        client_search: None,
    };
    tool(name, description, spec)
}

/// Reads `web_search_options`, which turns the search of a search model on.
pub(super) fn search_tool(reader: &mut Reader) -> Option<Tool> {
    reader.take_slot(SEARCH, |value| {
        let Value::Object(object) = value else {
            return Err(value);
        };
        let mut reader = Reader::new(object);
        let mut options = SearchOptions {
            context_size: reader.take("search_context_size", filled),
            ..SearchOptions::default()
        };
        let located = reader
            .peek("user_location")
            .is_some_and(|place| place.get("approximate").is_some_and(Value::is_object));
        if located {
            options.location = reader
                .object("user_location", |place| {
                    place.object("approximate", search::read_place)
                })
                .flatten();
        }
        let spec = ToolSpec::Builtin {
            tool: BuiltinTool::WebSearch,
            origin: ORIGIN,
            server: None,
            model: None,
            search: (options != SearchOptions::default()).then(|| Box::new(options)),
            image: None,
            mask: None,
            client_search: None,
        };
        let mut tool = tool(None, None, spec);
        tool.native = Some(Native::new(ORIGIN, reader.finish()));
        Ok((tool, Slot::Typed(Spelling::Plain)))
    })
}

fn mode_of(name: &str) -> Option<ToolChoice> {
    match name {
        "auto" => Some(ToolChoice::Auto),
        "none" => Some(ToolChoice::None),
        "required" | "any" => Some(ToolChoice::Required),
        _ => None,
    }
}

/// Reads `tool_choice`, or the `function_call` of old clients.
pub(super) fn read_choice(reader: &mut Reader) -> Option<ToolChoice> {
    let mode = |value: Value| {
        let (name, spelling) = token(value)?;
        match mode_of(&name) {
            Some(mode) => Ok((mode, spelling)),
            None => Err(Value::String(name)),
        }
    };
    if let Some(mode) = reader.take_spelled("tool_choice", mode) {
        return Some(mode);
    }
    if reader.peek("tool_choice").is_some_and(Value::is_object) {
        return reader.take_slot("tool_choice", |value| {
            if value.get("type").is_some_and(|kind| kind == ALLOWED) {
                return read_allowed(value);
            }
            read_named(value).map(|(tool, slot)| (ToolChoice::Tool { tool }, slot))
        });
    }
    if let Some(mode) = reader.take_spelled("function_call", mode) {
        return Some(mode);
    }
    if !is_filled(reader.peek("function_call")?.get("name")) {
        return None;
    }
    let name = reader
        .object("function_call", |call| call.take("name", filled))
        .flatten()?;
    let tool = client(name, ToolSyntax::Function);
    Some(ToolChoice::Tool { tool })
}

fn client(name: String, syntax: ToolSyntax) -> ToolRef {
    ToolRef::Client {
        name,
        namespace: None,
        syntax,
    }
}

const ALLOWED: &str = "allowed_tools";

fn read_named(value: Value) -> Result<(ToolRef, Slot), Value> {
    let (key, syntax) = match value.get("type").and_then(Value::as_str) {
        Some("custom") => ("custom", ToolSyntax::Custom),
        _ => ("function", ToolSyntax::Function),
    };
    let named = value.get(key).is_some_and(|t| is_filled(t.get("name")));
    let object = match value {
        Value::Object(object) if named => object,
        other => return Err(other),
    };
    let mut reader = Reader::new(object);
    let _ = reader.take_spelled("type", token);
    let name = reader.object(key, |tool| tool.take("name", filled));
    let tool = client(name.flatten().unwrap_or_default(), syntax);
    Ok((tool, Slot::Object(reader.finish())))
}

fn read_allowed(value: Value) -> Result<(ToolChoice, Slot), Value> {
    let mode = match value.pointer("/allowed_tools/mode").and_then(Value::as_str) {
        Some("auto") => AllowedMode::Auto,
        Some("required") => AllowedMode::Required,
        _ => return Err(value),
    };
    let object = match value {
        Value::Object(object) if object[ALLOWED]["tools"].is_array() => object,
        other => return Err(other),
    };
    let mut reader = Reader::new(object);
    let _ = reader.take_spelled("type", token);
    let tools = reader.object(ALLOWED, |allowed| {
        let _ = allowed.take_spelled("mode", token);
        allowed.list("tools", read_named)
    });
    let tools = tools.flatten().unwrap_or_default();
    let choice = ToolChoice::Allowed { mode, tools };
    Ok((choice, Slot::Object(reader.finish())))
}

/// The tools of a request and what it says about their use.
pub(super) struct Selection<'a> {
    pub tools: Vec<Tool>,
    pub choice: Option<ToolChoice>,
    pub parallel: Option<bool>,
    pub form: Form<'a>,
}

pub(super) fn write_all(
    selection: Selection<'_>,
    layout: &Layout,
    object: &mut Object,
    losses: &mut Losses,
) -> Result<(), Unsupported> {
    let Selection {
        tools,
        choice,
        parallel,
        form,
    } = selection;
    let (mut modern, mut functions) = (Vec::new(), Vec::new());
    for tool in tools {
        let has = |key: &str| {
            let layout = tool
                .native
                .as_ref()
                .and_then(|native| native.layout(ORIGIN));
            layout.is_some_and(|layout| layout.is_typed(key))
        };
        let legacy = matches!(tool.spec, ToolSpec::Function { .. }) && has("name");
        let search =
            matches!(&tool.spec, ToolSpec::Builtin { tool, .. } if *tool == BuiltinTool::WebSearch);
        let foreign = tool
            .native
            .as_ref()
            .is_none_or(|native| native.origin() != ORIGIN);
        if search && foreign && form.dialect != ChatDialect::OpenRouter {
            let target = Target {
                protocol: ORIGIN,
                dialect: form.dialect,
            };
            if !crate::urp::compat::supports_web_search(target, form.model) {
                return Err(unsupported("web search on this model"));
            }
            object.put(SEARCH, write_search(tool, losses));
        } else if search && !foreign && !has("type") {
            object.put(SEARCH, write_search(tool, losses));
        } else if legacy {
            functions.push(write_function(tool, &form, losses));
        } else {
            modern.extend(write(tool, &form, losses));
        }
    }
    let any = !modern.is_empty() || !functions.is_empty();
    for (key, tools) in [("tools", modern), ("functions", functions)] {
        if !tools.is_empty() {
            object.put(key, tools);
        }
    }
    // Without tools, the provider rejects what a client of another protocol may say about them.
    if !any && layout.is_empty() {
        return Ok(());
    }
    object.put_some("parallel_tool_calls", parallel);
    let Some(choice) = choice else { return Ok(()) };
    if layout.is_typed("function_call") {
        object.put("function_call", write_legacy_choice(choice, losses));
        return Ok(());
    }
    let same = |name: &str| mode_of(name).as_ref() == Some(&choice);
    match layout.token("tool_choice", same) {
        Some(name) => object.put("tool_choice", name),
        None => object.put("tool_choice", write_choice(choice, losses)),
    }
    Ok(())
}

/// Writes one definition, also for a message that adds tools. `None` for a tool that the upstream
/// has no form for, which is then listed.
pub(super) fn write(mut tool: Tool, form: &Form<'_>, losses: &mut Losses) -> Option<Value> {
    let layout = tool
        .native
        .take()
        .and_then(|native| native.into_layout(ORIGIN))
        .unwrap_or_default();
    let mut object = Map::new();
    let member = match &tool.spec {
        ToolSpec::Function { .. } => "function",
        ToolSpec::Custom { .. } => "custom",
        ToolSpec::Namespace { .. } => {
            losses.add(Owner::Tool, None, "namespace");
            return None;
        }
        ToolSpec::Builtin { .. } => return write_builtin(tool, layout, form, losses),
    };
    object.put("type", member);
    match tool.deferred.take() {
        Some(true) if layout.is_empty() && form.dialect != ChatDialect::OpenRouter => {
            losses.add(Owner::Tool, None, "deferred")
        }
        deferred => object.put_some("defer_loading", deferred),
    }
    let empty = Layout::default();
    let inner = layout.nested(member).unwrap_or(&empty);
    // Vendors read the marker next to the definition. Some clients put it into the definition.
    if let Some(cache) = tool.cache.take_if(|_| !has_marker(inner)) {
        put_marker(&cache, &layout, form, &mut object, losses);
    }
    let body = write_body(tool, inner, form, losses);
    object.put(member, body);
    Some(Value::Object(layout.fill(object)))
}

fn has_marker(layout: &Layout) -> bool {
    layout.is_typed(CACHE_CONTROL) || layout.is_typed(BREAKPOINT)
}

fn put_marker(
    cache: &CacheBreakpoint,
    layout: &Layout,
    form: &Form<'_>,
    object: &mut Object,
    losses: &mut Losses,
) {
    let known = has_marker(layout)
        || matches!(form.dialect, ChatDialect::OpenRouter | ChatDialect::Generic);
    if !known || !form.put_marker(cache, layout, object) {
        losses.add(Owner::Tool, None, "cache");
    }
}

fn write_function(mut tool: Tool, form: &Form<'_>, losses: &mut Losses) -> Value {
    let layout = tool
        .native
        .take()
        .and_then(|native| native.into_layout(ORIGIN))
        .unwrap_or_default();
    let body = write_body(tool, &layout, form, losses);
    Value::Object(layout.fill(body))
}

/// The definition itself. The caller took what stands next to it.
fn write_body(tool: Tool, layout: &Layout, form: &Form<'_>, losses: &mut Losses) -> Object {
    let Tool {
        name,
        description,
        spec,
        callers,
        deferred: _,
        detached,
        cache,
        group: _,
        native: _,
    } = tool;
    let mut lose = |present: bool, path: &str| {
        if present {
            losses.add(Owner::Tool, None, path);
        }
    };
    lose(!callers.is_empty(), "callers");
    lose(detached.is_some(), "detached");
    let mut object = Map::new();
    object.put_some("name", name);
    object.put_some("description", description);
    match spec {
        ToolSpec::Function {
            parameters,
            output_schema,
            strict,
        } => {
            object.put_some("parameters", parameters.map(schema::json_schema));
            // Other protocols of this provider are strict without the member.
            let says = layout.is_empty() && form.dialect == ChatDialect::OpenAi;
            object.put_some("strict", strict.or(says.then_some(false)));
            lose(output_schema.is_some(), "output_schema");
        }
        ToolSpec::Custom { format } => object.put_some("format", format.map(write_format)),
        ToolSpec::Namespace { .. } | ToolSpec::Builtin { .. } => {}
    }
    if let Some(cache) = cache {
        put_marker(&cache, layout, form, &mut object, losses);
    }
    object
}

fn write_format(format: CustomFormat) -> Value {
    match format {
        CustomFormat::Text => json!({"type": "text"}),
        CustomFormat::Grammar { syntax, definition } => json!({
            "type": "grammar",
            "grammar": {"syntax": syntax, "definition": definition},
        }),
    }
}

/// Whether the vendor runs a tool of this name.
fn runs(dialect: ChatDialect, name: &str) -> bool {
    let vendor = name.split([':', '_']).next();
    match dialect {
        ChatDialect::Generic => true,
        ChatDialect::DeepSeek => vendor == Some("deepseek"),
        ChatDialect::Vercel => vendor == Some("vercel"),
        ChatDialect::OpenRouter => !matches!(vendor, Some("deepseek" | "vercel")),
        ChatDialect::OpenAi => false,
    }
}

fn write_builtin(
    tool: Tool,
    layout: Layout,
    form: &Form<'_>,
    losses: &mut Losses,
) -> Option<Value> {
    let Tool {
        name,
        description,
        spec,
        callers: _,
        deferred,
        detached: _,
        cache,
        group: _,
        native: _,
    } = tool;
    let ToolSpec::Builtin {
        tool: kind,
        origin,
        server: _,
        model,
        search,
        image: _,
        mask: _,
        client_search: _,
    } = spec
    else {
        return None;
    };
    let dialect = form.dialect;
    let mut object = Map::new();
    let native = layout
        .token("type", |name| builtin_tool(name) == kind)
        .filter(|name| runs(dialect, name));
    match native {
        Some(name) => object.put("type", name),
        None if origin == ORIGIN && dialect == ChatDialect::Generic => {
            object.put("type", kind.as_str())
        }
        None if kind == BuiltinTool::WebSearch && dialect == ChatDialect::OpenRouter => {
            object.put("type", "openrouter:web_search")
        }
        None => {
            losses.add(Owner::Tool, None, kind.as_str());
            return None;
        }
    }
    let known = native.is_some();
    object.put_some("name", name);
    object.put_some("description", description);
    object.put_some("defer_loading", deferred.filter(|_| known));
    let mut parameters = Map::new();
    parameters.put_some("model", model);
    if let Some(search) = search {
        let SearchOptions {
            context_size,
            allowed_domains,
            blocked_domains,
            location,
            ..
        } = *search;
        parameters.put_some("search_context_size", context_size);
        search::write_domains(allowed_domains, blocked_domains, &mut parameters);
        parameters.put_some("user_location", location.map(search::write_location));
    }
    if !parameters.is_empty() {
        object.put("parameters", parameters);
    }
    if let Some(cache) = cache {
        put_marker(&cache, &layout, form, &mut object, losses);
    }
    // Another vendor cannot read what this one put next to the type.
    let layout = if known { layout } else { Layout::default() };
    Some(Value::Object(layout.fill(object)))
}

/// Writes `web_search_options`.
fn write_search(tool: Tool, losses: &mut Losses) -> Value {
    let mut object = Map::new();
    if let ToolSpec::Builtin {
        search: Some(search),
        ..
    } = tool.spec
    {
        let SearchOptions {
            context_size,
            allowed_domains,
            blocked_domains,
            location,
            ..
        } = *search;
        if !allowed_domains.is_empty() || !blocked_domains.is_empty() {
            losses.add(Owner::Tool, None, "search.domains");
        }
        object.put_some("search_context_size", context_size);
        if let Some(location) = location {
            let place = search::write_place(location);
            object.put(
                "user_location",
                json!({"type": "approximate", "approximate": place}),
            );
        }
    }
    let layout = tool.native.and_then(|native| native.into_layout(ORIGIN));
    Value::Object(layout.unwrap_or_default().fill(object))
}

fn write_choice(choice: ToolChoice, losses: &mut Losses) -> Value {
    let mut lose = || losses.add(Owner::Request, None, "tool_choice");
    match choice {
        ToolChoice::Auto => "auto".into(),
        ToolChoice::None => "none".into(),
        ToolChoice::Required => "required".into(),
        ToolChoice::Validated => {
            lose();
            "auto".into()
        }
        ToolChoice::Tool { tool } => write_reference(tool).unwrap_or_else(|| {
            lose();
            "auto".into()
        }),
        ToolChoice::Allowed { mode, tools } => {
            let mode = match mode {
                AllowedMode::Auto | AllowedMode::Validated => "auto",
                AllowedMode::Required => "required",
            };
            let tools: Vec<Value> = tools.into_iter().filter_map(write_reference).collect();
            json!({"type": ALLOWED, ALLOWED: {"mode": mode, "tools": tools}})
        }
    }
}

/// `None` for a tool that Chat cannot point at.
fn write_reference(reference: ToolRef) -> Option<Value> {
    match reference {
        ToolRef::Client { name, syntax, .. } => {
            let key = super::calls::members(syntax).0;
            Some(json!({"type": key, key: {"name": name}}))
        }
        ToolRef::Namespace { .. } | ToolRef::Builtin { .. } => None,
    }
}

fn write_legacy_choice(choice: ToolChoice, losses: &mut Losses) -> Value {
    match choice {
        ToolChoice::Tool {
            tool: ToolRef::Client { name, .. },
        } => json!({"name": name}),
        ToolChoice::None => "none".into(),
        ToolChoice::Auto => "auto".into(),
        _ => {
            losses.add(Owner::Request, None, "tool_choice");
            "auto".into()
        }
    }
}
