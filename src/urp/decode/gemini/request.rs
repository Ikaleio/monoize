//! Gemini `GenerateContentRequest` decoding (GEM-3, GEM-4, PG4).

use super::carriers::mark_signed_thought;
use super::config::{GenerationControls, strip_typed_generation_config, uses_text_response_format};
use super::parts::{content_parts_mut, decode_part_mut};
use super::proto_names::normalize_proto_json_names_in_place;
use super::tools::{decode_tool_choice, decode_tools, tool_config_extra};
use crate::urp::decode::split_extra;
use crate::urp::tool_signature::restore_request_call_signatures;
use crate::urp::{
    GEMINI_BODY_MODEL_KEY, GEMINI_CONTENT_EXTRA_KEY, GEMINI_OMITTED_ROLE_EXTRA_KEY,
    GEMINI_SYSTEM_EXTRA_KEY, GEMINI_TEXT_FORMAT_KEY, Node, OrdinaryRole, UrpRequest,
};
use serde_json::{Map, Value, json};
use std::collections::HashSet;

pub fn decode_request_owned(mut value: Value) -> Result<UrpRequest, String> {
    normalize_proto_json_names_in_place(&mut value);
    let obj = value
        .as_object_mut()
        .ok_or_else(|| "gemini request must be object".to_string())?;

    let mut input = Vec::new();
    if let Some(system) = obj.get_mut("systemInstruction") {
        decode_system_instruction_mut(system, &mut input)?;
    }
    let mut resolved_results = HashSet::new();
    if let Some(contents) = obj.get_mut("contents").and_then(Value::as_array_mut) {
        for content in contents.iter_mut().filter_map(Value::as_object_mut) {
            decode_content_mut(content, &mut input, &mut resolved_results)?;
        }
    }
    restore_request_call_signatures(&mut input).map_err(|error| error.to_string())?;

    let generation_config = obj.get("generationConfig").and_then(Value::as_object);
    let generation = GenerationControls::decode(generation_config);
    let mut extra_body = split_extra(
        obj,
        &[
            "model",
            "contents",
            "systemInstruction",
            "tools",
            "toolConfig",
            "stream",
            "streamGenerateContent",
        ],
    );
    // The path owns routing. Retain only the optional body field's resource-name shape.
    let model = obj.get("model").and_then(Value::as_str).unwrap_or_default();
    if !model.is_empty() {
        extra_body.insert(
            GEMINI_BODY_MODEL_KEY.into(),
            Value::Bool(model.starts_with("models/")),
        );
    }
    if generation_config.is_some_and(uses_text_response_format) {
        extra_body.insert(GEMINI_TEXT_FORMAT_KEY.into(), json!(true));
    }
    if let Some(config) = extra_body
        .get_mut("generationConfig")
        .and_then(Value::as_object_mut)
    {
        strip_typed_generation_config(config);
    }
    let tool_config = obj.get("toolConfig").and_then(Value::as_object);
    if let Some(extra) = tool_config
        .map(tool_config_extra)
        .filter(|extra| !extra.is_empty())
    {
        extra_body.insert(
            "toolConfig".into(),
            Value::Object(extra.into_iter().collect()),
        );
    }

    let output_modalities = crate::urp::image_generation::decode_modalities(
        generation_config.and_then(|c| c.get("responseModalities")),
    )?;
    let image_generation = super::image::decode_image_config(
        &mut extra_body,
        output_modalities
            .as_ref()
            .is_some_and(|m| m.iter().any(|v| v == "image")),
    )?;
    Ok(UrpRequest {
        output_modalities,
        image_generation,
        sampling: generation.sampling,
        logprobs: generation.logprobs,
        context: Default::default(),
        instructions_format: None,
        model: model.to_owned(),
        input,
        stream: obj
            .get("stream")
            .and_then(Value::as_bool)
            .or_else(|| obj.get("streamGenerateContent").and_then(Value::as_bool)),
        temperature: generation.temperature,
        top_p: generation.top_p,
        max_output_tokens: generation.max_output_tokens,
        reasoning: generation.reasoning,
        tools: obj
            .get("tools")
            .and_then(Value::as_array)
            .map(|tools| decode_tools(tools)),
        tool_choice: tool_config
            .and_then(|config| config.get("functionCallingConfig"))
            .and_then(decode_tool_choice),
        parallel_tool_calls: None,
        stop: generation.stop,
        verbosity: None,
        response_format: generation.response_format,
        user: None,
        extra_body,
    })
}

fn decode_system_instruction_mut(system: &mut Value, input: &mut Vec<Node>) -> Result<(), String> {
    let first = input.len();
    let system_extra = system
        .as_object()
        .filter(|system| system.contains_key("parts"))
        .map(|system| split_extra(system, &["parts"]))
        .filter(|extra| !extra.is_empty());
    let parts_target = match system.as_object_mut().and_then(|obj| obj.get_mut("parts")) {
        Some(parts) => parts,
        None => system,
    };
    for part in content_parts_mut(parts_target) {
        input.push(decode_part_mut(part, OrdinaryRole::System)?);
    }
    if let (Some(node), Some(extra)) = (input.get_mut(first), system_extra) {
        node.extra_body_mut().insert(
            GEMINI_SYSTEM_EXTRA_KEY.into(),
            Value::Object(extra.into_iter().collect()),
        );
    }
    Ok(())
}

fn decode_content_mut(
    content: &mut Map<String, Value>,
    input: &mut Vec<Node>,
    resolved_results: &mut HashSet<String>,
) -> Result<(), String> {
    let first = input.len();
    let role = match content.get("role").and_then(Value::as_str) {
        Some("model" | "assistant") => OrdinaryRole::Assistant,
        Some("system") => OrdinaryRole::System,
        Some("developer") => OrdinaryRole::Developer,
        _ => OrdinaryRole::User,
    };
    let content_extra = split_extra(content, &["role", "parts"]);
    if let Some(parts) = content.get_mut("parts") {
        for part in content_parts_mut(parts) {
            let mut node = decode_part_mut(part, role)?;
            mark_signed_thought(&mut node);
            if let Node::ToolResult {
                id, call_id, name, ..
            } = &mut node
            {
                if id.is_none()
                    && let Some(matching) = name
                        .as_deref()
                        .and_then(|name| unresolved_call_id(input, resolved_results, name))
                {
                    *call_id = matching;
                }
                resolved_results.insert(call_id.clone());
            }
            input.push(node);
        }
    }
    if let Some(node) = input.get_mut(first) {
        if !content.contains_key("role") {
            node.extra_body_mut()
                .insert(GEMINI_OMITTED_ROLE_EXTRA_KEY.into(), Value::Bool(true));
        }
        node.extra_body_mut().insert(
            GEMINI_CONTENT_EXTRA_KEY.into(),
            Value::Object(content_extra.into_iter().collect()),
        );
    }
    Ok(())
}

pub fn decode_request(value: &Value) -> Result<UrpRequest, String> {
    decode_request_owned(value.clone())
}

/// PG4d: a `functionResponse` without `id` answers the earliest call of the same name that no
/// earlier result answered, so parallel calls of one function keep their correlation.
fn unresolved_call_id(input: &[Node], resolved: &HashSet<String>, name: &str) -> Option<String> {
    input.iter().find_map(|node| match node {
        Node::ToolCall {
            call_id,
            name: call_name,
            ..
        } if call_name == name && !resolved.contains(call_id) => Some(call_id.clone()),
        _ => None,
    })
}
