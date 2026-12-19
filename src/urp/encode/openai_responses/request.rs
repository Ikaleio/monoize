//! Responses request bodies and the request echo of synthesized responses.

use super::image_generation::prepare_image_generation_request;
use super::input_items::{
    encode_input_items, encode_instruction_items, is_retained_instruction_node,
};
use super::media::reject_opaque_audio;
use super::tools::encode_tools;
use crate::urp::cache_breakpoint::{CacheWireTarget, materialize_wire_markers};
use crate::urp::encode::{
    EncodeContext, define_protocol_request_encoders, merge_extra, tool_choice_to_responses_value,
};
use crate::urp::media::MediaError;
use crate::urp::{
    InstructionsFormat, Node, ProviderProtocol, RESPONSES_LOGPROBS_POSITIONS_KEY,
    RESPONSES_NULL_EFFORT_KEY, ReasoningConfig, ResponseFormat, UrpRequest, is_internal_key,
};
use serde_json::{Map, Value, json};

define_protocol_request_encoders!(ProviderProtocol::Responses, encode_request_consuming);

fn encode_request_consuming(
    req: &mut UrpRequest,
    upstream_model: &str,
    ctx: &EncodeContext<'_>,
) -> Result<Value, MediaError> {
    crate::urp::media::prepare_request_in_place(req, ProviderProtocol::Responses)?;
    prepare_image_generation_request(req)?;
    reject_opaque_audio(&req.input)?;
    materialize_wire_markers(
        req,
        CacheWireTarget::Responses,
        ctx.capabilities.supports_explicit_cache_breakpoints,
    );
    let mut instructions = req
        .instructions_format
        .map(|format| retained_instructions(&mut req.input, format));
    let input_items = encode_input_items(
        &mut req.input,
        req.instructions_format.is_some(),
        &mut instructions,
        true,
    );
    Ok(encode_request_prepared_with_items(
        req,
        upstream_model,
        instructions,
        input_items,
    ))
}

/// STR3t: clones only instruction nodes and lightweight request controls for
/// `response_request_echo`, avoiding cloning the full conversation `input`.
pub(crate) fn clone_for_request_echo(req: &UrpRequest) -> UrpRequest {
    let instructions_only = req
        .input
        .iter()
        .filter(|node| is_retained_instruction_node(node))
        .cloned()
        .collect();
    UrpRequest {
        image_generation: req.image_generation.clone(),
        output_modalities: req.output_modalities.clone(),
        logprobs: req.logprobs.clone(),
        sampling: req.sampling.clone(),
        model: req.model.clone(),
        instructions_format: req.instructions_format,
        context: req.context.clone(),
        input: instructions_only,
        stream: req.stream,
        temperature: req.temperature,
        top_p: req.top_p,
        max_output_tokens: req.max_output_tokens,
        reasoning: req.reasoning.clone(),
        tools: req.tools.clone(),
        tool_choice: req.tool_choice.clone(),
        parallel_tool_calls: req.parallel_tool_calls,
        stop: req.stop.clone(),
        verbosity: req.verbosity.clone(),
        response_format: req.response_format.clone(),
        user: req.user.clone(),
        extra_body: req.extra_body.clone(),
    }
}

/// STR3t: the effective downstream request controls echoed on a synthesized Responses object.
/// The output format (`text`) and the safety identifier stay off the object, as on a
/// response from a protocol without those members.
pub(crate) fn response_request_echo(
    mut req: UrpRequest,
    supports_explicit_cache_breakpoints: bool,
) -> Value {
    req.input.retain(is_retained_instruction_node);
    materialize_wire_markers(
        &mut req,
        CacheWireTarget::Responses,
        supports_explicit_cache_breakpoints,
    );
    let model = req.model.clone();
    let mut encoded = encode_request_prepared(&mut req, &model);
    let encoded = encoded.as_object_mut().expect("responses request object");
    let mut echo = Map::new();
    for key in [
        "instructions",
        "tools",
        "tool_choice",
        "parallel_tool_calls",
        "temperature",
        "top_p",
        "top_logprobs",
        "reasoning",
        "max_output_tokens",
        "max_tool_calls",
        "metadata",
        "truncation",
        "service_tier",
        "prompt_cache_key",
        "user",
        "background",
    ] {
        if let Some(value) = encoded.remove(key) {
            echo.insert(key.to_string(), value);
        }
    }
    Value::Object(echo)
}

fn encode_request_prepared(req: &mut UrpRequest, upstream_model: &str) -> Value {
    let mut instructions = req
        .instructions_format
        .map(|format| retained_instructions(&mut req.input, format));
    let input_items = encode_input_items(
        &mut req.input,
        req.instructions_format.is_some(),
        &mut instructions,
        true,
    );
    encode_request_prepared_with_items(req, upstream_model, instructions, input_items)
}

fn encode_request_prepared_with_items(
    req: &UrpRequest,
    upstream_model: &str,
    instructions: Option<Value>,
    input_items: Vec<Value>,
) -> Value {
    let mut body = json!({
        "model": upstream_model,
        "input": Value::Array(input_items),
    });
    let obj = body.as_object_mut().expect("responses request object");

    if let Some(instructions) = instructions {
        obj.insert("instructions".to_string(), instructions);
    }
    if let Some(stream) = req.stream {
        obj.insert("stream".to_string(), Value::Bool(stream));
    }
    if let Some(temp) = req.temperature {
        obj.insert("temperature".to_string(), Value::from(temp));
    }
    if let Some(top_p) = req.top_p {
        obj.insert("top_p".to_string(), Value::from(top_p));
    }
    if let Some(max) = req.max_output_tokens {
        obj.insert("max_output_tokens".to_string(), Value::from(max));
    }
    if let Some(reasoning) = &req.reasoning
        && let Some(reasoning) = encode_reasoning_config(reasoning)
    {
        obj.insert("reasoning".to_string(), reasoning);
    }
    if let Some(tools) = &req.tools {
        obj.insert("tools".to_string(), Value::Array(encode_tools(tools)));
    }
    if let Some(choice) = &req.tool_choice {
        obj.insert(
            "tool_choice".to_string(),
            tool_choice_to_responses_value(choice),
        );
    }
    if let Some(parallel) = req.parallel_tool_calls {
        obj.insert("parallel_tool_calls".to_string(), Value::Bool(parallel));
    }
    if let Some(user) = &req.user {
        obj.insert("user".to_string(), Value::String(user.clone()));
    }
    if let Some(format) = &req.response_format {
        apply_response_format(obj, format);
    }
    if let Some(verbosity) = &req.verbosity {
        let text = obj.entry("text".to_string()).or_insert_with(|| json!({}));
        if !text.is_object() {
            *text = json!({});
        }
        text.as_object_mut()
            .expect("responses text object")
            .insert("verbosity".to_string(), Value::String(verbosity.clone()));
    }
    merge_text_config(obj, req.extra_body.get("text"));
    merge_extra(obj, &req.extra_body);
    if req.context.reset_response_parent {
        obj.insert("previous_response_id".into(), Value::Null);
    }
    crate::urp::logprobs::encode_request(&mut body, &req.logprobs, ProviderProtocol::Responses);
    restore_logprobs_include(&mut body, req);
    crate::urp::sampling::encode_request(&mut body, &req.sampling, ProviderProtocol::Responses);
    body
}

/// The shared encoder appends one selector. Put it back at the client's positions
/// without retaining a second copy of `include` or overriding a disabled config.
fn restore_logprobs_include(body: &mut Value, req: &UrpRequest) {
    let Some(Value::Array(positions)) = req.extra_body.get(RESPONSES_LOGPROBS_POSITIONS_KEY) else {
        return;
    };
    let Some(Value::Array(include)) = body.get_mut("include") else {
        return;
    };
    if include.last().and_then(Value::as_str) != Some("message.output_text.logprobs") {
        return;
    }
    let selector = include.pop().expect("the shared encoder appended logprobs");
    if positions.is_empty() {
        if include.is_empty() && !req.extra_body.contains_key("include") {
            body.as_object_mut()
                .expect("Responses request")
                .remove("include");
        }
        return;
    }
    if let [position] = positions.as_slice() {
        let index = position.as_u64().unwrap_or_default() as usize;
        include.insert(index.min(include.len()), selector);
        return;
    }
    let mut other = std::mem::take(include).into_iter();
    include.reserve(other.len() + positions.len());
    for index in positions.iter().filter_map(Value::as_u64) {
        let before = (index as usize).saturating_sub(include.len());
        include.extend(other.by_ref().take(before));
        include.push(selector.clone());
    }
    include.extend(other);
}

/// The `instructions` member restored from retained instruction nodes in their native format.
fn retained_instructions(input: &mut [Node], format: InstructionsFormat) -> Value {
    match format {
        InstructionsFormat::Null if !input.iter().any(is_retained_instruction_node) => Value::Null,
        InstructionsFormat::Items => Value::Array(encode_instruction_items(input)),
        _ => Value::String(
            input
                .iter()
                .filter_map(|node| match node {
                    Node::Text { content, .. } if is_retained_instruction_node(node) => {
                        Some(content.as_str())
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n"),
        ),
    }
}

fn encode_reasoning_config(reasoning: &ReasoningConfig) -> Option<Value> {
    let mut obj = Map::new();
    if reasoning.disabled() {
        obj.insert("effort".to_string(), json!("none"));
    } else if let Some(effort) = &reasoning.effort {
        obj.insert("effort".to_string(), json!(effort));
    } else if reasoning.extra_body.contains_key(RESPONSES_NULL_EFFORT_KEY) {
        obj.insert("effort".into(), Value::Null);
    }
    if let Some(mode) = &reasoning.mode
        && matches!(mode.as_str(), "standard" | "pro")
    {
        obj.insert("mode".into(), json!(mode));
    }
    if let Some(summary) = &reasoning.summary {
        obj.insert("summary".to_string(), json!(summary));
    }
    if let Some(experimental) = reasoning.control("experimental") {
        obj.insert("experimental".into(), experimental);
    }
    for (key, value) in &reasoning.extra_body {
        if !ReasoningConfig::is_control(key) && !is_internal_key(key) {
            obj.entry(key.clone()).or_insert_with(|| value.clone());
        }
    }
    (!obj.is_empty()).then_some(Value::Object(obj))
}

fn apply_response_format(obj: &mut Map<String, Value>, format: &ResponseFormat) {
    let format = match format {
        ResponseFormat::Text => json!({ "type": "text" }),
        ResponseFormat::JsonObject => json!({ "type": "json_object" }),
        ResponseFormat::JsonSchema { json_schema } => {
            let mut format = Map::new();
            format.insert("type".to_string(), json!("json_schema"));
            format.insert("name".to_string(), json!(json_schema.name));
            format.insert("schema".to_string(), json_schema.schema.clone());
            if let Some(description) = &json_schema.description {
                format.insert("description".to_string(), json!(description));
            }
            if let Some(strict) = json_schema.strict {
                format.insert("strict".to_string(), json!(strict));
            }
            merge_extra(&mut format, &json_schema.extra_body);
            Value::Object(format)
        }
    };
    obj.insert("text".to_string(), json!({ "format": format }));
}

/// Keeps unknown members of the source `text` object; generated `format` and `verbosity` win.
fn merge_text_config(obj: &mut Map<String, Value>, raw_text: Option<&Value>) {
    let Some(raw_text) = raw_text.and_then(Value::as_object) else {
        return;
    };
    let mut merged = raw_text.clone();
    merged
        .retain(|key, _| !is_internal_key(key) && !matches!(key.as_str(), "format" | "verbosity"));
    if let Some(generated) = obj.get("text").and_then(Value::as_object) {
        for (key, value) in generated {
            merged.insert(key.clone(), value.clone());
        }
    }
    obj.insert("text".to_string(), Value::Object(merged));
}
