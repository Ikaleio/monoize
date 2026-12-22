pub mod anthropic;
pub mod gemini;
mod media;
pub mod openai_chat;
pub mod openai_image;
pub mod openai_responses;
pub mod replicate;

pub use media::{
    parse_audio_node_from_obj, parse_compatible_media_node, parse_file_node_from_obj,
    parse_file_source_from_obj, parse_image_node_from_obj, parse_image_source_from_obj,
};
pub(crate) use media::{
    parse_compatible_media_node_mut, parse_image_node_from_obj_mut, take_data_url_in_place,
    validate_compatible_media_node,
};

use super::capabilities::ChatWirePath;
use crate::urp::{CustomToolDefinition, FunctionDefinition, Node, ToolDefinition, is_internal_key};
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value};
use std::collections::HashMap;

pub fn retain_wire_extra_fields(extra: &mut HashMap<String, Value>) {
    extra.retain(|key, _| !is_internal_key(key));
}

pub fn split_extra(obj: &Map<String, Value>, known: &[&str]) -> HashMap<String, Value> {
    let mut extra = HashMap::new();
    for (k, v) in obj {
        if !is_internal_key(k) && !known.contains(&k.as_str()) {
            extra.insert(k.clone(), v.clone());
        }
    }
    extra
}

pub(crate) fn tool_call_extra(
    obj: &Map<String, Value>,
    signature_path: &ChatWirePath,
) -> impl Iterator<Item = (String, Value)> {
    obj.iter()
        .filter(|(key, _)| !is_internal_key(key) && !TOOL_CALL_FIELDS.contains(&key.as_str()))
        .filter_map(move |(key, value)| {
            Some((key.clone(), signature_path.clone_opaque_extra(key, value)?))
        })
}

pub fn remove_untrusted_internal_keys(value: &mut Value) {
    match value {
        Value::Object(obj) => {
            obj.retain(|key, _| !is_internal_key(key));
            for child in obj.values_mut() {
                remove_untrusted_internal_keys(child);
            }
        }
        Value::Array(values) => {
            for child in values {
                remove_untrusted_internal_keys(child);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

pub fn deserialize_u64ish_default<'de, D>(deserializer: D) -> Result<u64, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(deserialize_u64ish_optional(deserializer)?.unwrap_or(0))
}

pub(crate) fn deserialize_u64ish_optional<'de, D>(deserializer: D) -> Result<Option<u64>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| value_to_u64(&value)))
}

// Some OpenAI-compatible providers report only visible output. An exact total
// distinguishes this from inclusive usage even when reasoning is smaller.
fn classify_openai_reasoning(mut usage: super::Usage) -> super::Usage {
    if usage.reported_token_counts
        && let Some(details) = &mut usage.output_details
        && details.reasoning_tokens > 0
        && details.modality_breakdown.as_ref().is_none_or(|m| {
            [
                m.audio_tokens,
                m.image_tokens,
                m.video_tokens,
                m.document_tokens,
            ]
            .into_iter()
            .flatten()
            .all(|n| n == 0)
        })
        && let Some(total) = usage.extra_body.get("total_tokens").and_then(value_to_u64)
    {
        details.reasoning_is_separate = usage
            .input_tokens
            .checked_add(usage.output_tokens)
            .and_then(|n| n.checked_add(details.reasoning_tokens))
            == Some(total);
    }
    usage
}

pub fn value_to_u64(value: &Value) -> Option<u64> {
    match value {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.parse::<u64>().ok(),
        _ => None,
    }
}

fn normalize_tool_parameters(params: Option<Value>) -> Option<Value> {
    let mut v = params?;
    if let Some(obj) = v.as_object_mut() {
        obj.entry("type".to_string())
            .or_insert_with(|| Value::String("object".to_string()));
    }
    Some(v)
}

fn string_field(obj: &Map<String, Value>, key: &str) -> Option<String> {
    obj.get(key).and_then(|v| v.as_str()).map(str::to_string)
}

fn parse_function_definition(function_obj: &Map<String, Value>) -> Option<FunctionDefinition> {
    Some(FunctionDefinition {
        response_schema: None,
        name: string_field(function_obj, "name")?,
        description: string_field(function_obj, "description"),
        parameters: normalize_tool_parameters(
            function_obj
                .get("parameters")
                .cloned()
                .or_else(|| function_obj.get("input_schema").cloned()),
        ),
        strict: function_obj.get("strict").and_then(|v| v.as_bool()),
        extra_body: split_extra(
            function_obj,
            &[
                "name",
                "description",
                "parameters",
                "input_schema",
                "strict",
            ],
        ),
    })
}

fn parse_custom_tool_definition(
    custom_obj: &Map<String, Value>,
    known_fields: &[&str],
) -> Option<CustomToolDefinition> {
    Some(CustomToolDefinition {
        name: string_field(custom_obj, "name")?,
        description: string_field(custom_obj, "description"),
        format: custom_obj.get("format").cloned(),
        extra_body: split_extra(custom_obj, known_fields),
    })
}

fn native_tool_definition(tool_type: String, obj: &Map<String, Value>) -> ToolDefinition {
    ToolDefinition {
        namespace: None,
        tools: None,
        origin_protocol: None,
        config: None,
        tool_type,
        name: string_field(obj, "name"),
        description: string_field(obj, "description"),
        function: None,
        custom: None,
        extra_body: split_extra(obj, &["type", "name", "description"]),
        cache_breakpoint: None,
    }
}

pub fn parse_tool_definition(raw: &Value) -> Option<ToolDefinition> {
    let obj = raw.as_object()?;
    let explicit_tool_type = obj.get("type").and_then(|v| v.as_str());
    let tool_type = explicit_tool_type.unwrap_or("function").to_string();

    if tool_type == "function" {
        let function_obj = obj.get("function").and_then(|v| v.as_object());
        if let Some(function_obj) = function_obj {
            return Some(ToolDefinition {
                namespace: string_field(obj, "namespace"),
                tools: None,
                origin_protocol: None,
                config: None,
                tool_type,
                name: None,
                description: None,
                function: Some(parse_function_definition(function_obj)?),
                custom: None,
                extra_body: split_extra(obj, &["type", "function", "namespace"]),
                cache_breakpoint: None,
            });
        }

        let mut function = parse_function_definition(obj)?;
        function.extra_body = HashMap::new();
        return Some(ToolDefinition {
            namespace: string_field(obj, "namespace"),
            tools: None,
            origin_protocol: None,
            config: None,
            tool_type,
            name: None,
            description: None,
            function: Some(function),
            custom: None,
            extra_body: split_extra(
                obj,
                &[
                    "type",
                    "name",
                    "description",
                    "parameters",
                    "input_schema",
                    "strict",
                    "namespace",
                ],
            ),
            cache_breakpoint: None,
        });
    }

    if tool_type == "custom" {
        if let Some(custom_obj) = obj.get("custom").and_then(|v| v.as_object())
            && let Some(custom) =
                parse_custom_tool_definition(custom_obj, &["name", "description", "format"])
        {
            return Some(ToolDefinition {
                namespace: string_field(obj, "namespace"),
                tools: None,
                origin_protocol: None,
                config: None,
                tool_type,
                name: None,
                description: None,
                function: None,
                custom: Some(custom),
                extra_body: split_extra(obj, &["type", "custom", "namespace"]),
                cache_breakpoint: None,
            });
        }

        if let Some(custom) = parse_custom_tool_definition(
            obj,
            &["type", "name", "description", "format", "namespace"],
        ) {
            return Some(ToolDefinition {
                namespace: string_field(obj, "namespace"),
                tools: None,
                origin_protocol: None,
                config: None,
                tool_type,
                name: None,
                description: None,
                function: None,
                custom: Some(custom),
                extra_body: HashMap::new(),
                cache_breakpoint: None,
            });
        }
    }

    explicit_tool_type.map(|_| {
        let mut tool = native_tool_definition(tool_type, obj);
        tool.namespace = string_field(obj, "namespace");
        tool.extra_body.remove("namespace");
        if tool.tool_type == "namespace" {
            tool.tools = obj
                .get("tools")
                .and_then(Value::as_array)
                .map(|tools| tools.iter().filter_map(parse_tool_definition).collect());
            tool.extra_body.remove("tools");
        } else {
            tool.config = Some(Value::Object(
                std::mem::take(&mut tool.extra_body).into_iter().collect(),
            ));
        }
        tool
    })
}

pub fn parse_tool_call_arguments_value(obj: &Map<String, Value>) -> Option<Value> {
    obj.get("arguments")
        .cloned()
        .or_else(|| obj.get("input").cloned())
        .or_else(|| obj.get("args").cloned())
        .or_else(|| {
            obj.get("function")
                .and_then(|value| value.as_object())
                .and_then(|function| {
                    function
                        .get("arguments")
                        .cloned()
                        .or_else(|| function.get("input").cloned())
                        .or_else(|| function.get("args").cloned())
                })
        })
        .or_else(|| {
            obj.get("custom")
                .and_then(|value| value.as_object())
                .and_then(|custom| custom.get("input").cloned())
        })
}

const TOOL_CALL_FIELDS: &[&str] = &[
    "type",
    "call_id",
    "namespace",
    "toolset_name",
    "id",
    "name",
    "arguments",
    "input",
    "args",
    "function",
    "custom",
];

pub fn parse_tool_call_node_from_obj(
    obj: &Map<String, Value>,
    signature_path: Option<&ChatWirePath>,
) -> Result<Option<Node>, String> {
    let item_type = obj.get("type").and_then(Value::as_str).unwrap_or_default();
    if !matches!(
        item_type,
        "tool_call" | "function_call" | "tool_use" | "custom_tool_call" | "function" | "custom"
    ) {
        return Ok(None);
    }
    let tool_type = if item_type == "custom_tool_call" || obj.contains_key("custom") {
        crate::urp::ToolCallType::Custom
    } else {
        crate::urp::ToolCallType::Function
    };

    let call_id = obj
        .get("call_id")
        .or_else(|| obj.get("id"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let payload_key = if tool_type == crate::urp::ToolCallType::Custom {
        "custom"
    } else {
        "function"
    };
    let name = obj
        .get("name")
        .and_then(|v| v.as_str())
        .or_else(|| {
            obj.get(payload_key)
                .and_then(|value| value.as_object())
                .and_then(|payload| payload.get("name"))
                .and_then(|v| v.as_str())
        })
        .unwrap_or("")
        .to_string();
    if call_id.is_empty() || name.is_empty() {
        return Ok(None);
    }
    let arguments = parse_tool_call_arguments_value(obj)
        .as_ref()
        .map(crate::urp::tool_call_json::argument_text)
        .transpose()
        .map_err(|error| format!("serialize Chat tool arguments: {error}"))?
        .unwrap_or_else(|| "{}".to_string());

    Ok(Some(Node::ToolCall {
        namespace: string_field(obj, "namespace").or_else(|| string_field(obj, "toolset_name")),
        signature: signature_path
            .and_then(|path| path.read_nonempty_str(obj))
            .map(|sig| Value::String(sig.to_owned())),
        id: obj
            .get("id")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        tool_type,
        call_id,
        name,
        arguments,
        extra_body: match signature_path {
            Some(path) => tool_call_extra(obj, path).collect(),
            None => split_extra(obj, TOOL_CALL_FIELDS),
        },
        cache_breakpoint: None,
    }))
}

pub fn value_to_text(v: &Value) -> String {
    if let Some(s) = v.as_str() {
        return s.to_string();
    }
    if let Some(arr) = v.as_array() {
        let mut out = String::new();
        for item in arr {
            if let Some(s) = item.as_str() {
                out.push_str(s);
                continue;
            }
            if let Some(obj) = item.as_object()
                && let Some(text) = obj.get("text").and_then(|x| x.as_str())
            {
                out.push_str(text);
            }
        }
        return out;
    }
    v.to_string()
}

fn normalize_openai_usage_details(obj: &mut Map<String, Value>) {
    for (key, aliases) in [
        ("prompt_tokens_details", INPUT_DETAIL_ALIASES),
        ("input_tokens_details", INPUT_DETAIL_ALIASES),
        ("completion_tokens_details", OUTPUT_DETAIL_ALIASES),
        ("output_tokens_details", OUTPUT_DETAIL_ALIASES),
    ] {
        match obj.get_mut(key) {
            Some(Value::Object(details)) => canonicalize_usage_detail_aliases(details, aliases),
            Some(_) => {
                obj.remove(key);
            }
            None => {}
        }
    }
}

const INPUT_DETAIL_ALIASES: &[(&str, &str)] = &[
    ("cache_read_tokens", "cached_tokens"),
    ("tool_prompt_input_tokens", "tool_prompt_tokens"),
];
const OUTPUT_DETAIL_ALIASES: &[(&str, &str)] = &[
    (
        "accepted_prediction_output_tokens",
        "accepted_prediction_tokens",
    ),
    (
        "rejected_prediction_output_tokens",
        "rejected_prediction_tokens",
    ),
];

/// PC9a: folds each alias into its canonical field. When both are present, the larger counter
/// wins.
fn canonicalize_usage_detail_aliases(details: &mut Map<String, Value>, aliases: &[(&str, &str)]) {
    for (alias, canonical) in aliases {
        let Some(alias_value) = details.remove(*alias) else {
            continue;
        };
        let keep_alias = match details.get(*canonical) {
            Some(existing) => {
                value_to_u64(&alias_value).unwrap_or(0) > value_to_u64(existing).unwrap_or(0)
            }
            None => true,
        };
        if keep_alias {
            details.insert((*canonical).to_string(), alias_value);
        }
    }
}

#[cfg(test)]
mod canonical_tool_definition_tests {
    use super::*;

    #[test]
    fn flat_custom_namespace_has_one_owner() {
        let tool = parse_tool_definition(&serde_json::json!({
            "type":"custom", "name":"patch", "namespace":"functions",
            "format":{"type":"text"}, "future":true
        }))
        .unwrap();
        assert_eq!(tool.namespace.as_deref(), Some("functions"));
        assert!(!tool.extra_body.contains_key("namespace"));
        let custom = tool.custom.unwrap();
        assert!(!custom.extra_body.contains_key("namespace"));
        assert_eq!(custom.extra_body.get("future"), Some(&Value::Bool(true)));
    }
}
