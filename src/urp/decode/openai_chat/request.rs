use super::message::{
    MESSAGE_BODY_FIELDS, attach_annotations, legacy_function_call_id, legacy_function_call_node,
    message_audio_node, push_content_nodes_mut, push_message, refusal_node, tool_call_nodes,
};
use super::reasoning::reasoning_nodes;
use crate::urp::decode::{
    parse_compatible_media_node_mut, parse_tool_definition, remove_untrusted_internal_keys,
    split_extra,
};
use crate::urp::{
    AudioSource, CHAT_CONTENT_SHAPE_EXTRA_KEY, CHAT_IMPLICIT_LOGPROBS_EXTRA_KEY,
    CHAT_LEGACY_FUNCTION_CHOICE_EXTRA_KEY, CHAT_LEGACY_FUNCTION_DEFINITION_EXTRA_KEY,
    CHAT_LEGACY_FUNCTION_RESULT_EXTRA_KEY, CHAT_MAX_TOKENS_FIELD_EXTRA_KEY,
    CHAT_MESSAGE_ITEM_EXTRA_KEY, CHAT_NULL_CONTROLS_EXTRA_KEY, CHAT_OMITTED_CONTENT_EXTRA_KEY,
    CHAT_REASONING_CONFIG_EXTRA_KEY, CHAT_THINKING_CONFIG_EXTRA_KEY, FileSource,
    JsonSchemaDefinition, Node, OrdinaryRole, ProviderProtocol, ReasoningConfig, ReasoningDisplay,
    ReasoningEffort, ReasoningMode, ReasoningSummaryMode, ResponseFormat, StopControl,
    ToolCallType, ToolChoice, ToolChoiceMode, ToolDefinition, ToolResultContent, ToolSelector,
    UrpRequest, is_internal_key,
};
use serde_json::{Map, Value};
use std::collections::HashMap;

pub fn decode_request(value: &Value) -> Result<UrpRequest, String> {
    decode_request_owned(value.clone())
}

/// Owned-value counterpart of [`decode_request`] that moves large message text
/// and media payloads out of `value` without cloning.
pub fn decode_request_owned(mut value: Value) -> Result<UrpRequest, String> {
    let mut request = decode_native_request_mut(&mut value)?;
    crate::urp::cache_breakpoint::decode_request_markers(
        &mut request,
        ProviderProtocol::ChatCompletion,
    );
    Ok(request)
}

fn decode_native_request_mut(value: &mut Value) -> Result<UrpRequest, String> {
    let obj = value
        .as_object_mut()
        .ok_or_else(|| "chat request must be object".to_string())?;

    if let Some(n) = obj.get("n").filter(|n| !n.is_null())
        && n.as_u64() != Some(1)
    {
        return Err("Chat Completions n must be null or the integer 1".to_string());
    }

    let model = obj
        .get("model")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing model".to_string())?
        .to_string();

    let messages = obj
        .get_mut("messages")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "missing messages".to_string())?;
    let mut input = decode_messages_mut(messages)?;

    let (tool_choice, legacy_function_choice_raw) = decode_tool_choice(obj);

    let mut extra_body = split_extra(
        obj,
        &[
            "model",
            "messages",
            "stream",
            "temperature",
            "top_p",
            "max_completion_tokens",
            "max_tokens",
            "reasoning_effort",
            "reasoning",
            "thinking",
            "tools",
            "functions",
            "tool_choice",
            "function_call",
            "parallel_tool_calls",
            "stop",
            "verbosity",
            "response_format",
            "user",
        ],
    );
    if let Some(raw_choice) = legacy_function_choice_raw {
        extra_body.insert(
            CHAT_LEGACY_FUNCTION_CHOICE_EXTRA_KEY.to_string(),
            raw_choice
                .as_object()
                .map(|obj| Value::Object(split_extra(obj, &["name"]).into_iter().collect()))
                .unwrap_or(Value::Null),
        );
    }
    let token_fields = ["max_completion_tokens", "max_tokens"];
    let token_field = token_fields
        .into_iter()
        .find(|field| obj.get(*field).and_then(Value::as_u64).is_some())
        .or_else(|| {
            token_fields
                .into_iter()
                .find(|field| obj.get(*field) == Some(&Value::Null))
        });
    if let Some(field) = token_field {
        extra_body.insert(
            CHAT_MAX_TOKENS_FIELD_EXTRA_KEY.to_string(),
            Value::String(field.to_string()),
        );
    }

    crate::urp::tool_signature::restore_request_call_signatures(&mut input)
        .map_err(|error| error.to_string())?;
    crate::urp::logprobs::strip_request_extras(&mut extra_body);
    let logprobs = crate::urp::logprobs::request_config(obj, ProviderProtocol::ChatCompletion);
    if logprobs.is_some() && obj.get("logprobs").is_none_or(Value::is_null) {
        extra_body.insert(CHAT_IMPLICIT_LOGPROBS_EXTRA_KEY.into(), Value::Bool(true));
    }
    crate::urp::sampling::strip_request_extras(&mut extra_body, ProviderProtocol::ChatCompletion);
    let (output_modalities, image_generation) = decode_image_generation_options(&mut extra_body)?;
    record_null_controls(obj, &mut extra_body);
    Ok(UrpRequest {
        output_modalities,
        image_generation,
        sampling: crate::urp::sampling::request_config(obj, ProviderProtocol::ChatCompletion),
        logprobs,
        context: Default::default(),
        instructions_format: None,
        model,
        input,
        stream: obj.get("stream").and_then(Value::as_bool),
        temperature: obj.get("temperature").and_then(Value::as_f64),
        top_p: obj.get("top_p").and_then(Value::as_f64),
        max_output_tokens: token_field.and_then(|field| obj[field].as_u64()),
        reasoning: decode_reasoning_config(obj),
        tools: decode_tools(obj),
        tool_choice,
        parallel_tool_calls: obj.get("parallel_tool_calls").and_then(Value::as_bool),
        stop: obj.get("stop").and_then(decode_stop_control),
        verbosity: obj
            .get("verbosity")
            .and_then(Value::as_str)
            .map(str::to_string),
        response_format: obj.get("response_format").and_then(parse_response_format),
        user: obj.get("user").and_then(Value::as_str).map(str::to_string),
        extra_body,
    })
}

fn record_null_controls(obj: &Map<String, Value>, extra_body: &mut HashMap<String, Value>) {
    // Typed options collapse null and absence. Keep only the names consumed by the
    // adapters; untyped nulls already travel through the normal extra-field policy.
    let null_controls: Vec<_> = obj
        .iter()
        .filter(|(key, value)| {
            value.is_null() && !is_internal_key(key) && !extra_body.contains_key(*key)
        })
        .map(|(key, _)| Value::String(key.clone()))
        .collect();
    if !null_controls.is_empty() {
        extra_body.insert(
            CHAT_NULL_CONTROLS_EXTRA_KEY.into(),
            Value::Array(null_controls),
        );
    }
}

fn decode_image_generation_options(
    extra_body: &mut HashMap<String, Value>,
) -> Result<
    (
        Option<Vec<String>>,
        Option<crate::urp::ImageGenerationOptions>,
    ),
    String,
> {
    let output_modalities =
        crate::urp::image_generation::decode_modalities(extra_body.remove("modalities").as_ref())?;
    let mut image = crate::urp::ImageGenerationOptions::default();
    let mut image_requested = output_modalities
        .as_ref()
        .is_some_and(|v| v.iter().any(|m| m == "image"));
    if let Some(config) = extra_body
        .get_mut("image_config")
        .and_then(Value::as_object_mut)
    {
        image_requested = true;
        for (key, field) in [
            ("aspect_ratio", &mut image.aspect_ratio),
            ("image_size", &mut image.resolution),
        ] {
            if let Some(value) = config.remove(key) {
                *field = Some(
                    value
                        .as_str()
                        .ok_or_else(|| format!("image_config.{key} must be a string"))?
                        .to_owned(),
                );
            }
        }
        if config.is_empty() {
            extra_body.remove("image_config");
        }
    }
    Ok((output_modalities, image_requested.then_some(image)))
}

fn decode_stop_control(value: &Value) -> Option<StopControl> {
    match value {
        Value::String(stop) => Some(StopControl::Single(stop.clone())),
        Value::Array(stops) => stops
            .iter()
            .map(|stop| stop.as_str().map(str::to_string))
            .collect::<Option<Vec<_>>>()
            .map(StopControl::Multiple),
        _ => None,
    }
}

fn decode_messages_mut(messages: &mut [Value]) -> Result<Vec<Node>, String> {
    let mut input = Vec::with_capacity(messages.len());
    let mut tool_call_types = HashMap::new();
    for raw_msg in messages {
        if raw_msg.as_object().is_some_and(|obj| {
            obj.get("configuration_update")
                .is_some_and(Value::is_object)
        }) {
            let msg_obj = raw_msg.as_object().expect("checked object");
            input.push(configuration_update_node(raw_msg, msg_obj));
            continue;
        }
        let Some(msg_obj) = raw_msg.as_object_mut() else {
            continue;
        };
        let role = match msg_obj.get("role").and_then(Value::as_str) {
            Some("function") => {
                input.push(legacy_function_result_node_mut(msg_obj)?);
                continue;
            }
            Some("tool") => {
                input.push(tool_result_node_mut(msg_obj, &tool_call_types)?);
                continue;
            }
            Some("system") => OrdinaryRole::System,
            Some("developer") => OrdinaryRole::Developer,
            Some("assistant") => OrdinaryRole::Assistant,
            _ => OrdinaryRole::User,
        };

        let mut nodes = reasoning_nodes(msg_obj, None);
        nodes.extend(message_audio_node(msg_obj, role));
        // The owned text decoder moves non-empty strings. Record the distinction before
        // that move; neither a missing member nor an explicit empty string has a text node.
        let omitted_content = match msg_obj.get("content") {
            None => Some(true),
            Some(Value::String(text)) if text.is_empty() => Some(false),
            _ => None,
        };
        let phase = msg_obj
            .get("phase")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if let Some(content) = msg_obj.get_mut("content") {
            push_content_nodes_mut(&mut nodes, content, role, phase.as_deref())?;
        }
        if let Some(images) = msg_obj.get("images") {
            super::message::push_message_images(&mut nodes, images, role)?;
        }
        attach_annotations(&mut nodes, msg_obj);
        nodes.extend(refusal_node(msg_obj));
        for tool_call in
            tool_call_nodes(msg_obj, None).chain(legacy_function_call_node(msg_obj)?.map(Ok))
        {
            let tool_call = tool_call?;
            if let Node::ToolCall {
                call_id, tool_type, ..
            } = &tool_call
            {
                tool_call_types.insert(call_id.clone(), *tool_type);
            }
            nodes.push(tool_call);
        }

        if role == OrdinaryRole::Assistant
            && let Some(omitted) = omitted_content
            && let Some(node) = nodes.last_mut()
        {
            node.extra_body_mut()
                .insert(CHAT_OMITTED_CONTENT_EXTRA_KEY.into(), Value::Bool(omitted));
        }
        if let Some(node) = nodes.last_mut() {
            mark_content_shape(msg_obj, node.extra_body_mut());
        }
        let mut extra_body = split_extra(msg_obj, MESSAGE_BODY_FIELDS);
        crate::urp::cache_breakpoint::attach_chat_message_marker(&mut nodes, &mut extra_body);
        push_message(&mut input, nodes, extra_body);
    }
    Ok(input)
}

// Keep only the native container, never a second copy of the typed parts.
fn mark_content_shape(message: &Map<String, Value>, extra: &mut HashMap<String, Value>) {
    let shape = match message.get("content") {
        Some(Value::Array(_)) => Value::Array(Vec::new()),
        Some(Value::Null) => Value::Null,
        _ => return,
    };
    extra.insert(CHAT_CONTENT_SHAPE_EXTRA_KEY.into(), shape);
}

fn legacy_function_result_node_mut(msg_obj: &mut Map<String, Value>) -> Result<Node, String> {
    let name = msg_obj
        .get("name")
        .and_then(Value::as_str)
        .map(str::to_string);
    let id = msg_obj
        .get("id")
        .and_then(Value::as_str)
        .map(str::to_string);
    let mut extra_body = split_extra(msg_obj, &["role", "id", "name", "content"]);
    mark_content_shape(msg_obj, &mut extra_body);
    extra_body.insert(
        CHAT_LEGACY_FUNCTION_RESULT_EXTRA_KEY.to_string(),
        Value::Bool(true),
    );
    let content = match msg_obj.get_mut("content") {
        Some(value) => decode_tool_result_content_mut(value)?,
        None => Vec::new(),
    };
    Ok(Node::ToolResult {
        signature: None,
        namespace: None,
        call_id: legacy_function_call_id(name.as_deref().unwrap_or_default()),
        name,
        id,
        tool_type: ToolCallType::Function,
        is_error: false,
        content,
        cache_breakpoint: None,
        extra_body,
    })
}

fn tool_result_node_mut(
    msg_obj: &mut Map<String, Value>,
    tool_call_types: &HashMap<String, ToolCallType>,
) -> Result<Node, String> {
    let call_id = msg_obj
        .get("tool_call_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let name = msg_obj
        .get("name")
        .and_then(Value::as_str)
        .map(str::to_string);
    let id = msg_obj
        .get("id")
        .and_then(Value::as_str)
        .map(str::to_string);
    let mut extra_body = split_extra(msg_obj, &["role", "id", "name", "tool_call_id", "content"]);
    mark_content_shape(msg_obj, &mut extra_body);
    let content = match msg_obj.get_mut("content") {
        Some(value) => decode_tool_result_content_mut(value)?,
        None => Vec::new(),
    };
    Ok(Node::ToolResult {
        signature: None,
        namespace: None,
        name,
        id,
        tool_type: tool_call_types
            .get(&call_id)
            .copied()
            .unwrap_or(ToolCallType::Function),
        call_id,
        is_error: false,
        content,
        cache_breakpoint: None,
        extra_body,
    })
}

fn decode_tool_result_content_mut(value: &mut Value) -> Result<Vec<ToolResultContent>, String> {
    let values: &mut [Value] = match value {
        Value::Null => return Ok(Vec::new()),
        Value::Array(values) => values.as_mut_slice(),
        _ => std::slice::from_mut(value),
    };
    let mut content = Vec::with_capacity(values.len());
    for value in values {
        if let Some(obj) = value.as_object_mut() {
            let kind = obj.get("type").and_then(Value::as_str);
            if matches!(kind, Some("input_text" | "output_text" | "text")) {
                let text_key = if obj.get("text").and_then(Value::as_str).is_some() {
                    Some("text")
                } else if obj.get("content").and_then(Value::as_str).is_some() {
                    Some("content")
                } else {
                    None
                };
                if let Some(key) = text_key {
                    let extra_body = split_extra(obj, &["type", "text", "content"]);
                    let text = match obj.get_mut(key) {
                        Some(Value::String(s)) => std::mem::take(s),
                        _ => unreachable!(),
                    };
                    content.push(ToolResultContent::Text {
                        text,
                        extra_body,
                        cache_breakpoint: None,
                    });
                    continue;
                }
            }
            if let Some(media) = parse_compatible_media_node_mut(obj, OrdinaryRole::User)? {
                content.push(tool_result_media(media));
                continue;
            }
        }
        let text = match value {
            Value::String(s) => std::mem::take(s),
            other => other.to_string(),
        };
        content.push(ToolResultContent::Text {
            text,
            extra_body: HashMap::new(),
            cache_breakpoint: None,
        });
    }
    Ok(content)
}

fn configuration_update_node(raw_msg: &Value, msg_obj: &Map<String, Value>) -> Node {
    Node::ProviderItem {
        id: msg_obj
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_string),
        origin_protocol: ProviderProtocol::ChatCompletion,
        role: OrdinaryRole::System,
        item_type: msg_obj
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("configuration_update")
            .to_string(),
        body: crate::urp::encode::sanitize_provider_item_wire_body(raw_msg),
        extra_body: HashMap::from([(CHAT_MESSAGE_ITEM_EXTRA_KEY.to_string(), Value::Bool(true))]),
    }
}

/// Tool results carry no audio variant; audio travels as a file with the same source.
fn tool_result_media(node: Node) -> ToolResultContent {
    match node {
        Node::Image {
            metadata,
            source,
            extra_body,
            ..
        } => ToolResultContent::Image {
            metadata,
            source,
            extra_body,
        },
        Node::File {
            metadata,
            source,
            extra_body,
            ..
        } => ToolResultContent::File {
            metadata,
            source,
            extra_body,
        },
        Node::Audio {
            metadata,
            source,
            extra_body,
            ..
        } => ToolResultContent::File {
            metadata,
            source: match source {
                AudioSource::Base64 { media_type, data } => FileSource::Base64 { media_type, data },
                AudioSource::Url { url } => FileSource::Url { url },
            },
            extra_body,
        },
        _ => unreachable!("parse_compatible_media_node yields only media nodes"),
    }
}

fn decode_tools(obj: &Map<String, Value>) -> Option<Vec<ToolDefinition>> {
    let modern_tools = obj.get("tools").and_then(Value::as_array);
    let legacy_functions = obj.get("functions").and_then(Value::as_array);
    if modern_tools.is_none() && legacy_functions.is_none() {
        return None;
    }
    Some(
        modern_tools
            .into_iter()
            .flatten()
            .filter_map(|raw| {
                let mut tool = parse_tool_definition(raw)?;
                tool.origin_protocol = Some(ProviderProtocol::ChatCompletion);
                Some(tool)
            })
            .chain(
                legacy_functions
                    .into_iter()
                    .flatten()
                    .filter_map(legacy_function_definition),
            )
            .collect(),
    )
}

fn legacy_function_definition(value: &Value) -> Option<ToolDefinition> {
    let wrapper = Value::Object(Map::from_iter([
        ("type".to_string(), Value::String("function".to_string())),
        ("function".to_string(), value.clone()),
    ]));
    let mut tool = parse_tool_definition(&wrapper)?;
    tool.origin_protocol = Some(ProviderProtocol::ChatCompletion);
    tool.extra_body.insert(
        CHAT_LEGACY_FUNCTION_DEFINITION_EXTRA_KEY.to_string(),
        Value::Bool(true),
    );
    Some(tool)
}

/// `tool_choice` wins over the deprecated `function_call`; the latter also returns its
/// sanitized raw value so unknown members survive.
fn decode_tool_choice(obj: &Map<String, Value>) -> (Option<ToolChoice>, Option<Value>) {
    if let Some(choice) = obj.get("tool_choice").filter(|choice| !choice.is_null()) {
        let mut choice = choice.clone();
        remove_untrusted_internal_keys(&mut choice);
        return (Some(ToolChoice::from_value(choice)), None);
    }
    let Some(raw) = obj.get("function_call").filter(|choice| !choice.is_null()) else {
        return (None, None);
    };
    let Some(choice) = legacy_function_choice(raw) else {
        return (None, None);
    };
    let mut raw = raw.clone();
    remove_untrusted_internal_keys(&mut raw);
    (Some(choice), Some(raw))
}

fn legacy_function_choice(value: &Value) -> Option<ToolChoice> {
    if let Some(mode) = value.as_str() {
        return Some(ToolChoice::Mode(ToolChoiceMode::from_wire(mode)));
    }
    let name = value.as_object()?.get("name")?.as_str()?;
    Some(ToolChoice::specific(ToolSelector::function(
        name.to_owned(),
    )))
}

fn decode_reasoning_config(obj: &Map<String, Value>) -> Option<ReasoningConfig> {
    let reasoning_obj = obj.get("reasoning").and_then(Value::as_object);
    let thinking_obj = obj.get("thinking").and_then(Value::as_object);
    let effort = reasoning_obj
        .and_then(|reasoning| reasoning.get("effort"))
        .and_then(Value::as_str)
        .or_else(|| obj.get("reasoning_effort").and_then(Value::as_str))
        .map(ReasoningEffort::from_wire);

    if effort.is_none() && reasoning_obj.is_none() && thinking_obj.is_none() {
        return None;
    }

    let mut extra_body = HashMap::new();
    if let Some(reasoning) = reasoning_obj {
        let mut reasoning = reasoning.clone();
        reasoning.retain(|key, _| {
            !is_internal_key(key)
                && !matches!(
                    key.as_str(),
                    "effort" | "summary" | "max_tokens" | "enabled"
                )
        });
        extra_body.insert(
            CHAT_REASONING_CONFIG_EXTRA_KEY.to_string(),
            Value::Object(reasoning),
        );
    }
    if let Some(thinking) = thinking_obj {
        let mut thinking = thinking.clone();
        thinking.retain(|key, _| {
            !is_internal_key(key) && !matches!(key.as_str(), "type" | "budget_tokens" | "display")
        });
        extra_body.insert(
            CHAT_THINKING_CONFIG_EXTRA_KEY.to_string(),
            Value::Object(thinking),
        );
    }
    Some(ReasoningConfig {
        effort,
        experimental: None,
        summary: reasoning_obj
            .and_then(|v| v.get("summary"))
            .and_then(Value::as_str)
            .map(ReasoningSummaryMode::from_wire),
        mode: thinking_obj
            .and_then(|v| v.get("type"))
            .and_then(Value::as_str)
            .map(ReasoningMode::from_wire)
            .or_else(|| {
                reasoning_obj
                    .and_then(|v| v.get("enabled"))
                    .and_then(Value::as_bool)
                    .map(|enabled| {
                        if enabled {
                            ReasoningMode::Enabled
                        } else {
                            ReasoningMode::Disabled
                        }
                    })
            }),
        budget_tokens: thinking_obj
            .and_then(|v| v.get("budget_tokens"))
            .or_else(|| reasoning_obj.and_then(|v| v.get("max_tokens")))
            .and_then(Value::as_u64),
        display: thinking_obj
            .and_then(|v| v.get("display"))
            .and_then(Value::as_str)
            .map(ReasoningDisplay::from_wire),
        extra_body,
    })
}

fn parse_response_format(value: &Value) -> Option<ResponseFormat> {
    match value {
        Value::String(format) => match format.as_str() {
            "json_object" => Some(ResponseFormat::JsonObject),
            "text" => Some(ResponseFormat::Text),
            _ => None,
        },
        Value::Object(obj) => match obj.get("type").and_then(Value::as_str)? {
            "text" => Some(ResponseFormat::Text),
            "json_object" => Some(ResponseFormat::JsonObject),
            "json_schema" => {
                let schema_obj = obj.get("json_schema")?.as_object()?;
                Some(ResponseFormat::JsonSchema {
                    json_schema: JsonSchemaDefinition {
                        name: schema_obj.get("name")?.as_str()?.to_string(),
                        description: schema_obj
                            .get("description")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        schema: schema_obj.get("schema").cloned().unwrap_or(Value::Null),
                        strict: schema_obj.get("strict").and_then(Value::as_bool),
                        extra_body: split_extra(
                            schema_obj,
                            &["name", "schema", "description", "strict"],
                        ),
                    },
                })
            }
            _ => None,
        },
        _ => None,
    }
}
