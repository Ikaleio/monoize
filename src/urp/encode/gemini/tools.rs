//! Gemini `tools` and `toolConfig` encoding (PG4g, PG4h, PG4j, GEM-4).

use crate::urp::compat::tools::{GeminiToolMapping, ProtocolToolRules, gemini_tool_mapping};
use crate::urp::decode::gemini::native_schema_types;
use crate::urp::encode::EncodeContext;
use crate::urp::{
    FunctionDefinition, GEMINI_PARAMETERS_JSON_SCHEMA_EXTRA_KEY,
    GEMINI_RESPONSE_JSON_SCHEMA_EXTRA_KEY, GEMINI_TOOL_GROUP_EXTRA_KEY, ProviderProtocol,
    ToolChoice, ToolChoiceMode, ToolDefinition, ToolSelector, UrpRequest, is_internal_key,
};
use serde_json::{Map, Value, json};

pub(super) fn validate_tools(req: &UrpRequest, rules: &ProtocolToolRules) -> Result<(), String> {
    for tool in req.tools.as_deref().unwrap_or_default() {
        if tool.tool_type != "function"
            && tool.origin_protocol != Some(ProviderProtocol::Gemini)
            && gemini_tool_mapping(tool, rules).is_none()
        {
            return Err(format!(
                "Gemini has no equivalent for tool type {}.",
                tool.tool_type
            ));
        }
    }
    Ok(())
}

/// Replay adjacent members of the same native Tool together, in typed order. Imported
/// declarations share one Tool and mapped built-ins follow it, once per kind.
pub(super) fn encode_tools(tools: &[ToolDefinition], ctx: &EncodeContext<'_>) -> Vec<Value> {
    let mut encoded = Vec::new();
    let mut builtin = Vec::new();
    let group_id = |tool: &ToolDefinition| {
        tool.extra_body
            .get(GEMINI_TOOL_GROUP_EXTRA_KEY)
            .and_then(Value::as_u64)
    };
    for group in tools.chunk_by(|a, b| {
        if ctx.same_family {
            let (left, right) = (group_id(a), group_id(b));
            if left.is_some() || right.is_some() {
                return left == right;
            }
        }
        a.origin_protocol != Some(ProviderProtocol::Gemini)
            && b.origin_protocol != Some(ProviderProtocol::Gemini)
    }) {
        let mut entry = Map::new();
        let mut declarations = Vec::new();
        for tool in group {
            if tool.tool_type == "function"
                && let Some(function) = &tool.function
            {
                declarations.push(encode_function_declaration(function));
            } else if tool.origin_protocol == Some(ProviderProtocol::Gemini) {
                if let Some(config) = &tool.config {
                    entry.insert(tool.tool_type.clone(), config.clone());
                }
            } else if let Some(mapping) = gemini_tool_mapping(tool, ctx.tool_rules) {
                let key = match mapping {
                    GeminiToolMapping::Search => "googleSearch",
                    GeminiToolMapping::CodeExecution => "codeExecution",
                    GeminiToolMapping::UrlContext => "urlContext",
                    GeminiToolMapping::ImageOutput => continue,
                };
                if !builtin.contains(&key) {
                    builtin.push(key);
                }
            }
        }
        if !declarations.is_empty() {
            entry.insert("functionDeclarations".into(), Value::Array(declarations));
        }
        if !entry.is_empty() {
            encoded.push(Value::Object(entry));
        }
    }
    encoded.extend(builtin.into_iter().map(|key| json!({key: {}})));
    encoded
}

fn encode_function_declaration(function: &FunctionDefinition) -> Value {
    let mut obj = Map::new();
    obj.insert("name".into(), json!(function.name));
    // FunctionDeclaration.description is a required field.
    obj.insert(
        "description".into(),
        json!(function.description.as_deref().unwrap_or_default()),
    );
    // The native placement marker selects `Schema` members over the JSON Schema members.
    let native =
        |marker: &str| function.extra_body.get(marker).and_then(Value::as_bool) == Some(false);
    if let Some(parameters) = &function.parameters {
        if native(GEMINI_PARAMETERS_JSON_SCHEMA_EXTRA_KEY) {
            obj.insert("parameters".into(), native_schema_types(parameters, true));
        } else {
            obj.insert("parametersJsonSchema".into(), parameters.clone());
        }
    }
    if let Some(schema) = &function.response_schema {
        if native(GEMINI_RESPONSE_JSON_SCHEMA_EXTRA_KEY) {
            obj.insert("response".into(), native_schema_types(schema, true));
        } else {
            obj.insert("responseJsonSchema".into(), schema.clone());
        }
    }
    // Typed members own their names: native extras never restore a deleted schema.
    for (key, value) in &function.extra_body {
        if !is_internal_key(key)
            && !obj.contains_key(key)
            && !matches!(
                key.as_str(),
                "name"
                    | "description"
                    | "parameters"
                    | "parametersJsonSchema"
                    | "response"
                    | "responseJsonSchema"
            )
        {
            obj.insert(key.clone(), value.clone());
        }
    }
    Value::Object(obj)
}

/// The `toolConfig` member: retained native members with the typed function-calling mode.
pub(super) fn encode_tool_config(req: &UrpRequest) -> Map<String, Value> {
    let mut config = req
        .extra_body
        .get("toolConfig")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut function_config = config
        .remove("functionCallingConfig")
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    function_config.remove("mode");
    function_config.remove("allowedFunctionNames");
    // Function-calling modes constrain function declarations only; without declarations a
    // typed choice has nothing to select and is omitted.
    let has_declarations = req.tools.as_deref().is_some_and(|tools| {
        tools
            .iter()
            .any(|tool| tool.tool_type == "function" && tool.function.is_some())
    });
    if has_declarations && let Some(choice) = req.tool_choice.as_ref().and_then(encode_tool_choice)
    {
        function_config.extend(choice);
    }
    if !function_config.is_empty() {
        config.insert(
            "functionCallingConfig".into(),
            Value::Object(function_config),
        );
    }
    config
}

fn encode_tool_choice(choice: &ToolChoice) -> Option<Map<String, Value>> {
    let (mode, names) = match choice {
        ToolChoice::Mode(mode) => (gemini_mode(mode, false), Vec::new()),
        ToolChoice::AllowedTools { mode, tools, .. } => {
            let names: Vec<Value> = if *mode == ToolChoiceMode::None {
                Vec::new()
            } else {
                tools
                    .iter()
                    .filter_map(|selector| match selector {
                        ToolSelector::Function { name, .. } => Some(json!(name)),
                        _ => None,
                    })
                    .collect()
            };
            (gemini_mode(mode, !names.is_empty()), names)
        }
        ToolChoice::Specific {
            selector: ToolSelector::Function { name, .. },
            ..
        } => ("ANY", vec![json!(name)]),
        _ => return None,
    };
    let mut config = Map::new();
    config.insert("mode".into(), json!(mode));
    if !names.is_empty() {
        config.insert("allowedFunctionNames".into(), Value::Array(names));
    }
    Some(config)
}

fn gemini_mode(mode: &ToolChoiceMode, has_names: bool) -> &'static str {
    match mode {
        ToolChoiceMode::None => "NONE",
        ToolChoiceMode::Required => "ANY",
        ToolChoiceMode::Validated => "VALIDATED",
        ToolChoiceMode::Custom(mode) if mode == "any" => "ANY",
        _ if has_names => "VALIDATED",
        _ => "AUTO",
    }
}
