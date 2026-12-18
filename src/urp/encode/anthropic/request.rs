use super::media::messages_media_error_body;
use super::messages::encode_conversation;
use super::thinking::{encode_thinking_controls, validate_generated_thinking_controls};
use super::tools::{encode_tool_choice, encode_tools, prepare_schema_custom_tools};
use crate::urp::cache_breakpoint::{CacheWireTarget, materialize_wire_markers};
use crate::urp::encode::{EncodeContext, merge_extra, with_builtin_context};
use crate::urp::media::MediaError;
use crate::urp::{
    MESSAGES_OUTPUT_CONFIG_EXTRA_KEY, MESSAGES_THINKING_CONFIG_EXTRA_KEY, ProviderProtocol,
    ResponseFormat, StopControl, UrpRequest,
};
use serde_json::{Map, Value, json};

pub fn encode_request(req: &UrpRequest, upstream_model: &str) -> Value {
    with_builtin_context(ProviderProtocol::Messages, None, upstream_model, |ctx| {
        let mut cloned = req.clone();
        encode_request_inner(&mut cloned, upstream_model, ctx, false, true)
    })
    .unwrap_or_else(|error| messages_media_error_body(error.message()))
}

pub fn encode_request_checked(req: &UrpRequest, upstream_model: &str) -> Result<Value, MediaError> {
    with_builtin_context(ProviderProtocol::Messages, None, upstream_model, |ctx| {
        encode_request_with_context(req, upstream_model, ctx)
    })
}

/// Encodes a Messages request with the target capabilities and validates generated thinking
/// controls. Explicit client thinking controls and sampling parameters pass through.
pub fn encode_request_with_context(
    req: &UrpRequest,
    upstream_model: &str,
    ctx: &EncodeContext<'_>,
) -> Result<Value, MediaError> {
    let mut prepared = req.clone();
    encode_request_inner(&mut prepared, upstream_model, ctx, true, true)
}

pub fn encode_request_with_context_consuming(
    req: &mut UrpRequest,
    upstream_model: &str,
    ctx: &EncodeContext<'_>,
    consume_input: bool,
) -> Result<Value, MediaError> {
    encode_request_inner(req, upstream_model, ctx, true, consume_input)
}

fn encode_request_inner(
    req: &mut UrpRequest,
    upstream_model: &str,
    ctx: &EncodeContext<'_>,
    checked: bool,
    consume_input: bool,
) -> Result<Value, MediaError> {
    if !consume_input {
        let mut prepared = req.clone();
        return encode_request_inner(&mut prepared, upstream_model, ctx, checked, true);
    }
    prepare_request_in_place(req, ctx)?;
    let (system, messages) = encode_conversation(&mut req.input, checked, true)?;
    let obj =
        encode_prepared_request_with_conversation(req, upstream_model, ctx, system, messages)?;
    if checked {
        let explicit = |key: &str| {
            req.reasoning
                .as_ref()
                .is_some_and(|reasoning| reasoning.extra_body.contains_key(key))
        };
        validate_generated_thinking_controls(
            &obj,
            upstream_model,
            ctx.capabilities,
            explicit(MESSAGES_THINKING_CONFIG_EXTRA_KEY),
            explicit(MESSAGES_OUTPUT_CONFIG_EXTRA_KEY),
        )?;
    }
    let mut body = Value::Object(obj);
    crate::urp::sampling::encode_request(&mut body, &req.sampling, ProviderProtocol::Messages);
    Ok(body)
}

fn prepare_request_in_place(
    req: &mut UrpRequest,
    ctx: &EncodeContext<'_>,
) -> Result<(), MediaError> {
    crate::urp::media::prepare_request_in_place(req, ProviderProtocol::Messages)?;
    prepare_schema_custom_tools(req)?;
    materialize_wire_markers(
        req,
        CacheWireTarget::Messages,
        ctx.capabilities.supports_explicit_cache_breakpoints,
    );
    Ok(())
}

fn encode_prepared_request_with_conversation(
    req: &UrpRequest,
    upstream_model: &str,
    ctx: &EncodeContext<'_>,
    system: Vec<Value>,
    messages: Vec<Value>,
) -> Result<Map<String, Value>, String> {
    let mut obj = Map::new();
    obj.insert("model".to_string(), json!(upstream_model));
    obj.insert("messages".to_string(), Value::Array(messages));
    // DeepSeek's native Messages endpoint accepts omission; the Anthropic fallback
    // limit is not a client instruction and can exceed the provider's output limit.
    let native_deepseek = ctx.same_family
        && upstream_model
            .rsplit('/')
            .next()
            .is_some_and(|name| name.starts_with("deepseek-"));
    let default_limit = ctx
        .capabilities
        .default_max_tokens
        .filter(|_| !native_deepseek);
    if let Some(max_tokens) = req.max_output_tokens.or(default_limit) {
        obj.insert("max_tokens".to_string(), Value::from(max_tokens));
    }
    if !system.is_empty() {
        obj.insert("system".to_string(), Value::Array(system));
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
    if let Some(tools) = &req.tools {
        obj.insert("tools".to_string(), Value::Array(encode_tools(tools)));
    }
    if let Some(choice) = &req.tool_choice {
        obj.insert(
            "tool_choice".to_string(),
            encode_tool_choice(choice, req.parallel_tool_calls),
        );
    } else if req.parallel_tool_calls == Some(false)
        && req.tools.as_ref().is_some_and(|tools| !tools.is_empty())
    {
        obj.insert(
            "tool_choice".to_string(),
            json!({ "type": "auto", "disable_parallel_tool_use": true }),
        );
    }
    if let Some(reasoning) = &req.reasoning {
        encode_thinking_controls(&mut obj, reasoning, ctx);
    }
    if let Some(stop) = &req.stop {
        let stops = match stop {
            StopControl::Single(stop) => vec![Value::String(stop.clone())],
            StopControl::Multiple(stops) => stops
                .iter()
                .map(|stop| Value::String(stop.clone()))
                .collect(),
        };
        obj.insert("stop_sequences".to_string(), Value::Array(stops));
    }
    merge_extra(&mut obj, &req.extra_body);
    if let Some(user) = &req.user {
        let user_id = Value::String(user.clone());
        match obj.get_mut("metadata") {
            Some(Value::Object(metadata)) => {
                metadata.insert("user_id".to_string(), user_id);
            }
            _ => {
                obj.insert(
                    "metadata".to_string(),
                    Value::Object(Map::from_iter([("user_id".to_string(), user_id)])),
                );
            }
        }
    }
    if let Some(format) = &req.response_format {
        apply_response_format(&mut obj, format);
    }
    Ok(obj)
}

fn apply_response_format(obj: &mut Map<String, Value>, format: &ResponseFormat) {
    let output_config = match obj.remove("output_config") {
        Some(Value::Object(output_config)) => Some(output_config),
        _ => None,
    };
    match format {
        ResponseFormat::JsonSchema { json_schema } => {
            let mut output_config = output_config.unwrap_or_default();
            let mut messages_format = match output_config.remove("format") {
                Some(Value::Object(format)) => format,
                _ => Map::new(),
            };
            messages_format.insert("type".to_string(), json!("json_schema"));
            messages_format.insert("schema".to_string(), json_schema.schema.clone());
            merge_extra(&mut messages_format, &json_schema.extra_body);
            output_config.insert("format".to_string(), Value::Object(messages_format));
            obj.insert("output_config".to_string(), Value::Object(output_config));
        }
        ResponseFormat::Text | ResponseFormat::JsonObject => {
            let Some(mut output_config) = output_config else {
                return;
            };
            output_config.remove("format");
            if !output_config.is_empty() {
                obj.insert("output_config".to_string(), Value::Object(output_config));
            }
        }
    }
}
