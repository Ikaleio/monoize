use crate::urp::decode::remove_untrusted_internal_keys;
use crate::urp::encode::merge_extra;
use crate::urp::{
    FunctionDefinition, MESSAGES_CUSTOM_TOOL_TYPE_EXTRA_KEY, Node, ProviderProtocol, ToolCallType,
    ToolChoice, ToolChoiceMode, ToolDefinition, ToolSelector, UrpRequest,
};
use serde_json::{Map, Value, json};
use std::collections::HashSet;

pub(super) fn encode_tools(tools: &[ToolDefinition]) -> Vec<Value> {
    tools.iter().filter_map(encode_tool).collect()
}

fn encode_tool(tool: &ToolDefinition) -> Option<Value> {
    let mut item = Map::new();
    match tool.tool_type.as_str() {
        "function" => {
            let function = tool.function.as_ref()?;
            if tool.extra_body.get(MESSAGES_CUSTOM_TOOL_TYPE_EXTRA_KEY) == Some(&Value::Bool(true))
            {
                item.insert("type".into(), json!("custom"));
            }
            item.insert("name".to_string(), Value::String(function.name.clone()));
            if let Some(description) = &function.description {
                item.insert(
                    "description".to_string(),
                    Value::String(description.clone()),
                );
            }
            item.insert(
                "input_schema".to_string(),
                function.parameters.clone().unwrap_or_else(|| {
                    json!({
                        "type": "object",
                        "properties": {},
                        "additionalProperties": true
                    })
                }),
            );
            if let Some(strict) = function.strict {
                item.insert("strict".to_string(), Value::Bool(strict));
            }
            merge_extra(&mut item, &function.extra_body);
        }
        "custom" => {
            let custom = tool.custom.as_ref()?;
            item.insert("type".to_string(), Value::String("custom".to_string()));
            item.insert("name".to_string(), Value::String(custom.name.clone()));
            if let Some(description) = &custom.description {
                item.insert(
                    "description".to_string(),
                    Value::String(description.clone()),
                );
            }
            if let Some(format) = &custom.format {
                item.insert("format".to_string(), format.clone());
            }
            merge_extra(&mut item, &custom.extra_body);
        }
        // A server tool from another protocol family has no Messages form.
        _ if tool
            .origin_protocol
            .is_some_and(|origin| origin != ProviderProtocol::Messages) =>
        {
            return None;
        }
        tool_type => {
            if let Some(config) = tool.config.as_ref().and_then(Value::as_object) {
                item.clone_from(config);
            }
            item.remove("name");
            item.remove("description");
            item.insert("type".to_string(), Value::String(tool_type.to_string()));
            if let Some(name) = &tool.name {
                item.insert("name".to_string(), Value::String(name.clone()));
            }
            if let Some(description) = &tool.description {
                item.insert(
                    "description".to_string(),
                    Value::String(description.clone()),
                );
            }
        }
    }
    merge_extra(&mut item, &tool.extra_body);
    Some(Value::Object(item))
}

pub(super) fn encode_tool_choice(choice: &ToolChoice, parallel_tool_calls: Option<bool>) -> Value {
    if let ToolChoice::Mode(mode) = choice {
        return match mode {
            ToolChoiceMode::Auto => tool_choice_object("auto", parallel_tool_calls),
            ToolChoiceMode::Required => tool_choice_object("any", parallel_tool_calls),
            ToolChoiceMode::None => json!({ "type": "none" }),
            _ => Value::String(mode.as_str().to_owned()),
        };
    }
    let named = matches!(
        choice,
        ToolChoice::Specific {
            selector: ToolSelector::Function { .. },
            ..
        }
    );
    let mut value = choice.to_value(named.then_some(false));
    remove_untrusted_internal_keys(&mut value);
    if let Value::Object(obj) = &mut value {
        obj.remove("disable_parallel_tool_use");
        if named {
            obj.insert("type".into(), json!("tool"));
        } else if obj.get("type").and_then(Value::as_str) == Some("required") {
            obj.insert("type".into(), json!("any"));
        }
        if obj.get("type").and_then(Value::as_str) != Some("none") {
            insert_disable_parallel(obj, parallel_tool_calls);
        }
    }
    value
}

fn tool_choice_object(mode: &str, parallel_tool_calls: Option<bool>) -> Value {
    let mut obj = Map::new();
    obj.insert("type".to_string(), Value::String(mode.to_string()));
    insert_disable_parallel(&mut obj, parallel_tool_calls);
    Value::Object(obj)
}

fn insert_disable_parallel(obj: &mut Map<String, Value>, parallel_tool_calls: Option<bool>) {
    if let Some(enabled) = parallel_tool_calls {
        obj.insert(
            "disable_parallel_tool_use".to_string(),
            Value::Bool(!enabled),
        );
    }
}

/// Rewrites custom tools that declare an object `input_schema` as function tools, with
/// their calls, results, and a forced choice, since Messages has no freeform tool form.
pub(super) fn prepare_schema_custom_tools(req: &mut UrpRequest) -> Result<(), String> {
    let mut identities = HashSet::new();
    for tool in req.tools.iter_mut().flatten() {
        if tool.tool_type != "custom" {
            continue;
        }
        let Some(custom) = &mut tool.custom else {
            continue;
        };
        let Some(schema) = custom
            .extra_body
            .remove("input_schema")
            .or_else(|| tool.extra_body.remove("input_schema"))
        else {
            continue;
        };
        tool.extra_body.remove("input_schema");
        if !schema.is_object() || schema.get("type").and_then(Value::as_str) != Some("object") {
            return Err(format!(
                "Messages custom tool {} requires an object input_schema",
                custom.name
            ));
        }
        if let Some(custom) = tool.custom.take() {
            identities.insert((tool.namespace.clone(), custom.name.clone()));
            tool.tool_type = "function".to_string();
            tool.function = Some(FunctionDefinition {
                response_schema: None,
                name: custom.name,
                description: custom.description,
                parameters: Some(schema),
                strict: None,
                extra_body: custom.extra_body,
            });
        }
    }
    if identities.is_empty() {
        return Ok(());
    }
    let mut call_ids = HashSet::new();
    for node in &mut req.input {
        if let Node::ToolCall {
            tool_type,
            namespace,
            name,
            call_id,
            arguments,
            ..
        } = node
            && *tool_type == ToolCallType::Custom
            && identities.contains(&(namespace.clone(), name.clone()))
        {
            if !crate::urp::tool_call_json::parse_tool_call_json(arguments)
                .is_ok_and(|value| value.is_object())
            {
                return Err(format!(
                    "Messages custom tool {name} input must be a complete JSON object"
                ));
            }
            *tool_type = ToolCallType::Function;
            call_ids.insert(call_id.clone());
        }
    }
    for node in &mut req.input {
        if let Node::ToolResult {
            tool_type, call_id, ..
        } = node
            && *tool_type == ToolCallType::Custom
            && call_ids.contains(call_id)
        {
            *tool_type = ToolCallType::Function;
        }
    }
    if let Some(choice) = &mut req.tool_choice {
        for selector in choice.selectors_mut() {
            if let ToolSelector::Custom {
                name, namespace, ..
            } = selector
                && identities.contains(&(namespace.clone(), name.clone()))
            {
                selector.convert_custom_to_function();
            }
        }
    }
    Ok(())
}
