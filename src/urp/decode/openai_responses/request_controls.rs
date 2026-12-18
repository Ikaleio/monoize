use crate::urp::decode::{remove_untrusted_internal_keys, split_extra};
use crate::urp::{
    JsonSchemaDefinition, ProviderProtocol, RESPONSES_NULL_EFFORT_KEY, ReasoningConfig,
    ReasoningEffort, ReasoningMode, ReasoningSummaryMode, ResponseFormat, ToolChoice,
    ToolDefinition,
};
use serde_json::{Map, Value};

pub(super) fn reasoning_config(
    reasoning_obj: &Map<String, Value>,
) -> Result<ReasoningConfig, String> {
    let mut config = ReasoningConfig {
        effort: reasoning_obj
            .get("effort")
            .and_then(Value::as_str)
            .map(ReasoningEffort::from_wire),
        summary: reasoning_obj
            .get("summary")
            .and_then(Value::as_str)
            .map(ReasoningSummaryMode::from_wire),
        mode: reasoning_obj
            .get("mode")
            .and_then(Value::as_str)
            .map(ReasoningMode::from_wire),
        extra_body: split_extra(
            reasoning_obj,
            &["effort", "summary", "mode", "experimental"],
        ),
        ..Default::default()
    };
    if reasoning_obj.get("effort") == Some(&Value::Null) {
        config
            .extra_body
            .insert(RESPONSES_NULL_EFFORT_KEY.into(), Value::Bool(true));
    }
    if let Some(mut experimental) = reasoning_obj.get("experimental").cloned() {
        remove_untrusted_internal_keys(&mut experimental);
        config.set_control("experimental", Some(experimental))?;
    }
    Ok(config)
}

pub(super) fn mark_responses_tool_origin(tool: &mut ToolDefinition) {
    if let Some(children) = &mut tool.tools {
        for child in children {
            mark_responses_tool_origin(child);
        }
    }
    if tool.tool_type != "custom" {
        tool.origin_protocol = Some(ProviderProtocol::Responses);
    }
}

pub(super) fn tool_choice_from_value(mut value: Value) -> ToolChoice {
    remove_untrusted_internal_keys(&mut value);
    let mut choice = ToolChoice::from_value(value);
    choice.nest();
    choice
}

pub(super) fn parse_response_format(value: &Value) -> Option<ResponseFormat> {
    let obj = value.as_object()?;
    match obj.get("type").and_then(Value::as_str)? {
        "json_schema" => {
            let schema_obj = obj
                .get("json_schema")
                .and_then(Value::as_object)
                .unwrap_or(obj);
            let name = schema_obj.get("name")?.as_str()?.to_string();
            Some(ResponseFormat::JsonSchema {
                json_schema: JsonSchemaDefinition {
                    name,
                    description: schema_obj
                        .get("description")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    schema: schema_obj.get("schema").cloned().unwrap_or(Value::Null),
                    strict: schema_obj.get("strict").and_then(Value::as_bool),
                    extra_body: split_extra(
                        schema_obj,
                        &["type", "name", "description", "schema", "strict"],
                    ),
                },
            })
        }
        "json_object" => Some(ResponseFormat::JsonObject),
        "text" => Some(ResponseFormat::Text),
        _ => None,
    }
}
