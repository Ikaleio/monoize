use super::messages::{encode_messages, prepare_assistant_images};
use super::tools::{
    encode_legacy_function_choice, encode_legacy_functions, encode_tools, tool_choice_names_any,
};
use super::{ChatDialect, ChatEncodeError, merge_chat_wire_extra};
use crate::urp::capabilities::{MaxTokensField, merge_chat_json};
use crate::urp::compat::ProtocolToolRules;
use crate::urp::encode::{EncodeContext, tool_choice_to_chat_value, with_builtin_context};
use crate::urp::reasoning::budget_to_effort;
use crate::urp::{
    CHAT_IMPLICIT_LOGPROBS_EXTRA_KEY, CHAT_LEGACY_FUNCTION_CHOICE_EXTRA_KEY,
    CHAT_MAX_TOKENS_FIELD_EXTRA_KEY, CHAT_NULL_CONTROLS_EXTRA_KEY, CHAT_REASONING_CONFIG_EXTRA_KEY,
    CHAT_THINKING_CONFIG_EXTRA_KEY, MESSAGES_THINKING_CONFIG_EXTRA_KEY, Node, OrdinaryRole,
    ProviderProtocol, ReasoningConfig, ReasoningDisplay, ReasoningEffort, ReasoningMode,
    ReasoningSummaryMode, ResponseFormat, StopControl, UrpRequest, is_internal_key,
};
use serde_json::{Map, Value, json};

pub fn encode_request(req: &UrpRequest, upstream_model: &str, dialect: ChatDialect) -> Value {
    encode_request_checked(req, upstream_model, dialect)
        .unwrap_or_else(|error| crate::urp::media::error_body(error.error.message()))
}

pub fn encode_request_checked(
    req: &UrpRequest,
    upstream_model: &str,
    dialect: ChatDialect,
) -> Result<Value, ChatEncodeError> {
    with_builtin_context(
        ProviderProtocol::ChatCompletion,
        Some(dialect),
        upstream_model,
        |ctx| encode_request_with_context(req, upstream_model, dialect, ctx),
    )
}

pub fn encode_request_with_context(
    req: &UrpRequest,
    upstream_model: &str,
    dialect: ChatDialect,
    ctx: &EncodeContext<'_>,
) -> Result<Value, ChatEncodeError> {
    let mut prepared = req.clone();
    encode_request_with_context_consuming(&mut prepared, upstream_model, dialect, ctx, true)
}

/// Encodes `req`, moving large text and media buffers out of `req.input` when
/// `consume_input` is true so callers that immediately drop `req.input` avoid
/// duplicating multi-MiB payloads.
pub fn encode_request_with_context_consuming(
    req: &mut UrpRequest,
    upstream_model: &str,
    dialect: ChatDialect,
    ctx: &EncodeContext<'_>,
    consume_input: bool,
) -> Result<Value, ChatEncodeError> {
    if !consume_input {
        let mut prepared = req.clone();
        return encode_request_with_context_consuming(
            &mut prepared,
            upstream_model,
            dialect,
            ctx,
            true,
        );
    }
    // Chat rejects ordinary assistant image parts before message encoding.
    prepare_assistant_images(&mut req.input, ctx.capabilities.extract_markdown_images);
    crate::urp::media::prepare_request_in_place(req, crate::urp::media::MediaTarget::Chat(dialect))
        .map_err(|error| ChatEncodeError {
            code: "unsupported_media",
            error,
        })?;
    crate::urp::cache_breakpoint::materialize_wire_markers(
        req,
        crate::urp::cache_breakpoint::CacheWireTarget::Chat(dialect),
        ctx.capabilities.supports_explicit_cache_breakpoints,
    );
    // PC2.11: an empty assistant text carries nothing and must not split the assistant turn.
    req.input.retain(|node| !is_empty_assistant_text(node));
    let messages = encode_messages(&mut req.input, dialect, ctx.capabilities, true);
    encode_prepared_request_with_messages(req, upstream_model, dialect, ctx, messages)
}

fn is_empty_assistant_text(node: &Node) -> bool {
    matches!(node, Node::Text {
        role: OrdinaryRole::Assistant,
        content,
        citations,
        extra_body,
        ..
    } if content.is_empty()
        && citations.is_empty()
        && extra_body.keys().all(|key| is_internal_key(key)))
}

fn encode_prepared_request_with_messages(
    req: &UrpRequest,
    upstream_model: &str,
    dialect: ChatDialect,
    ctx: &EncodeContext<'_>,
    messages: Vec<Value>,
) -> Result<Value, ChatEncodeError> {
    let caps = ctx.capabilities;
    let mut body = json!({
        "model": upstream_model,
        "messages": messages,
    });

    let obj = body.as_object_mut().expect("chat request object");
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
        let key = max_tokens_field_key(req, dialect, caps.max_tokens_field);
        obj.insert(key.to_string(), Value::from(max));
    }
    encode_tool_controls(obj, req, dialect, ctx.tool_rules)?;
    if let Some(stop) = &req.stop {
        let value = match stop {
            StopControl::Single(stop) => Value::String(stop.clone()),
            StopControl::Multiple(stops) => Value::Array(
                stops
                    .iter()
                    .map(|stop| Value::String(stop.clone()))
                    .collect(),
            ),
        };
        obj.insert("stop".to_string(), value);
    }
    if let Some(verbosity) = &req.verbosity {
        obj.insert("verbosity".to_string(), Value::String(verbosity.clone()));
    }
    if let Some(format) = &req.response_format {
        obj.insert(
            "response_format".to_string(),
            encode_response_format(format),
        );
    }
    if let Some(user) = &req.user {
        obj.insert("user".to_string(), Value::String(user.clone()));
    }

    merge_chat_wire_extra(obj, &req.extra_body);
    if let Some(reasoning) = &req.reasoning {
        encode_reasoning_controls(obj, reasoning, dialect, ctx);
    }
    encode_image_and_stream_options(obj, req, dialect, ctx);

    crate::urp::logprobs::encode_request(
        &mut body,
        &req.logprobs,
        ProviderProtocol::ChatCompletion,
    );
    // Chat validates top_logprobs against an explicit logprobs flag. Do not repair
    // the native request using the enablement inferred for cross-protocol translation.
    if ctx.same_family
        && req
            .logprobs
            .as_ref()
            .is_some_and(|cfg| cfg.enabled && cfg.top_k.is_some())
        && super::flag_set(&req.extra_body, CHAT_IMPLICIT_LOGPROBS_EXTRA_KEY)
    {
        body.as_object_mut()
            .expect("chat request object")
            .remove("logprobs");
    }
    crate::urp::sampling::encode_request(
        &mut body,
        &req.sampling,
        ProviderProtocol::ChatCompletion,
    );
    // Sampling and logprobs replace their wire fields. Restore native nulls only
    // after those encoders run, without overriding any typed control.
    if ctx.same_family
        && let Some(Value::Array(fields)) = req.extra_body.get(CHAT_NULL_CONTROLS_EXTRA_KEY)
    {
        let obj = body.as_object_mut().expect("chat request object");
        for field in fields.iter().filter_map(Value::as_str) {
            obj.entry(field).or_insert(Value::Null);
        }
    }
    if let Some(overlay) = &caps.chat_reasoning_summary_request
        && req.reasoning.as_ref().is_some_and(wants_visible_reasoning)
    {
        merge_chat_json(&mut body, overlay.clone());
    }
    Ok(body)
}

fn max_tokens_field_key(
    req: &UrpRequest,
    dialect: ChatDialect,
    default_field: MaxTokensField,
) -> &str {
    let client_field = req
        .extra_body
        .get(CHAT_MAX_TOKENS_FIELD_EXTRA_KEY)
        .and_then(Value::as_str)
        .filter(|field| matches!(*field, "max_tokens" | "max_completion_tokens"));
    match client_field {
        Some(_)
            if dialect == ChatDialect::DeepSeek && default_field == MaxTokensField::MaxTokens =>
        {
            "max_tokens"
        }
        Some(field) => field,
        None => match default_field {
            MaxTokensField::MaxCompletionTokens => "max_completion_tokens",
            MaxTokensField::MaxTokens => "max_tokens",
        },
    }
}

fn encode_image_and_stream_options(
    obj: &mut Map<String, Value>,
    req: &UrpRequest,
    dialect: ChatDialect,
    ctx: &EncodeContext<'_>,
) {
    if let Some(modalities) = &req.output_modalities {
        obj.insert("modalities".into(), json!(modalities));
    } else if req.image_generation.is_some() && !ctx.same_family {
        obj.insert("modalities".into(), json!(["text", "image"]));
    }
    if let Some(options) = &req.image_generation {
        for (key, value) in [
            ("aspect_ratio", &options.aspect_ratio),
            ("image_size", &options.resolution),
        ] {
            if let Some(value) = value {
                let image = obj.entry("image_config").or_insert_with(|| json!({}));
                if let Some(image) = image.as_object_mut() {
                    image.insert(key.into(), json!(value));
                }
            }
        }
    }
    if dialect != ChatDialect::Vercel {
        obj.remove("providerOptions");
    }
    if req.stream != Some(true) {
        return;
    }
    if ctx.capabilities.stream_options_include_usage {
        match obj.get_mut("stream_options") {
            Some(Value::Object(options)) => {
                options.insert("include_usage".to_string(), Value::Bool(true));
            }
            _ => {
                obj.insert("stream_options".to_string(), json!({"include_usage": true}));
            }
        }
    } else if let Some(Value::Object(options)) = obj.get_mut("stream_options") {
        options.remove("include_usage");
        if options.is_empty() {
            obj.remove("stream_options");
        }
    }
}

fn wants_visible_reasoning(reasoning: &ReasoningConfig) -> bool {
    if let Some(summary) = &reasoning.summary {
        return *summary != ReasoningSummaryMode::None;
    }
    !reasoning.disabled()
        && (reasoning.effort.is_some() || reasoning.budget_tokens.is_some_and(|budget| budget > 0))
        && reasoning.display != Some(ReasoningDisplay::Omitted)
}

/// Tool controls accompany encoded tools; without a tool list they pass through as given.
fn encode_tool_controls(
    obj: &mut Map<String, Value>,
    req: &UrpRequest,
    dialect: ChatDialect,
    tool_rules: &ProtocolToolRules,
) -> Result<(), ChatEncodeError> {
    let mut dropped_tool_names = Vec::new();
    let mut emit_tool_controls = true;
    if let Some(tools) = &req.tools {
        let (modern_tools, dropped) = encode_tools(tools, dialect, tool_rules)?;
        dropped_tool_names = dropped;
        let legacy_functions = encode_legacy_functions(tools);
        if !modern_tools.is_empty() {
            obj.insert("tools".to_string(), Value::Array(modern_tools));
        }
        if !legacy_functions.is_empty() {
            obj.insert("functions".to_string(), Value::Array(legacy_functions));
        }
        emit_tool_controls = obj.contains_key("tools") || obj.contains_key("functions");
    }
    if emit_tool_controls {
        if let Some(tc) = &req.tool_choice {
            if let Some(raw_legacy_choice) =
                req.extra_body.get(CHAT_LEGACY_FUNCTION_CHOICE_EXTRA_KEY)
            {
                if let Some(choice) = encode_legacy_function_choice(tc, raw_legacy_choice) {
                    obj.insert("function_call".to_string(), choice);
                }
            } else if tool_choice_names_any(tc, &dropped_tool_names) {
                obj.insert("tool_choice".to_string(), json!("auto"));
            } else {
                obj.insert("tool_choice".to_string(), tool_choice_to_chat_value(tc));
            }
        }
        if let Some(parallel) = req.parallel_tool_calls {
            obj.insert("parallel_tool_calls".to_string(), Value::Bool(parallel));
        }
    }
    Ok(())
}

/// RC4 for Chat targets, by dialect.
fn encode_reasoning_controls(
    obj: &mut Map<String, Value>,
    reasoning: &ReasoningConfig,
    dialect: ChatDialect,
    ctx: &EncodeContext<'_>,
) {
    let reasoning_details = ctx.capabilities.chat_reasoning_details;
    let structured_reasoning =
        reasoning_details && matches!(dialect, ChatDialect::OpenRouter | ChatDialect::Vercel);
    let native_reasoning = reasoning
        .extra_body
        .get(CHAT_REASONING_CONFIG_EXTRA_KEY)
        .and_then(Value::as_object)
        .filter(|_| reasoning_details);
    let native_thinking = reasoning
        .extra_body
        .get(CHAT_THINKING_CONFIG_EXTRA_KEY)
        .and_then(Value::as_object);
    // A native `thinking` object owns mode and budget.
    let budget = reasoning
        .budget_tokens
        .filter(|_| native_thinking.is_none());
    let mode = reasoning
        .mode
        .as_ref()
        .filter(|_| native_thinking.is_none());
    let inferred;
    let effort = if reasoning.disabled() {
        Some(&ReasoningEffort::None)
    } else if let Some(effort) = &reasoning.effort {
        Some(effort)
    } else if native_reasoning.is_none()
        && !structured_reasoning
        && matches!(mode, Some(ReasoningMode::Enabled | ReasoningMode::Adaptive))
        && let Some(budget) = budget
    {
        inferred = budget_to_effort(budget, ctx.effective_budget_tiers());
        Some(&inferred)
    } else {
        None
    };

    if let Some(native) = native_reasoning {
        let mut controls = native.clone();
        controls.retain(|key, _| {
            !matches!(
                key.as_str(),
                "effort" | "summary" | "max_tokens" | "enabled"
            )
        });
        // Keep both explicit controls, even if this provider will reject the combination.
        // Native enabled:false also needs no synthesized effort:"none".
        if let Some(effort) = &reasoning.effort {
            controls.insert("effort".into(), json!(effort));
        }
        if let Some(budget) = budget {
            controls.insert("max_tokens".into(), json!(budget));
        }
        if let Some(summary) = &reasoning.summary {
            controls.insert("summary".into(), json!(summary));
        }
        if let Some(mode) = mode {
            controls.insert("enabled".into(), json!(*mode != ReasoningMode::Disabled));
        }
        obj.insert("reasoning".into(), Value::Object(controls));
    } else if let Some(effort) = effort {
        if dialect == ChatDialect::DeepSeek && *effort == ReasoningEffort::None {
            // DeepSeek toggles thinking only via `thinking.type`; `reasoning_effort` takes
            // low/high/max.
            if native_thinking.is_none() {
                obj.insert("thinking".into(), json!({ "type": "disabled" }));
            }
        } else if dialect == ChatDialect::Vercel {
            let mut controls = json!({ "effort": effort });
            if !ctx.same_family && !reasoning.disabled() {
                // Translated effort alone does not request visible reasoning.
                if reasoning.display == Some(ReasoningDisplay::Omitted)
                    || reasoning.summary == Some(ReasoningSummaryMode::None)
                    || (reasoning.display.is_none() && reasoning.summary.is_none())
                {
                    controls["exclude"] = Value::Bool(true);
                }
                if reasoning
                    .extra_body
                    .contains_key(MESSAGES_THINKING_CONFIG_EXTRA_KEY)
                    && mode == Some(&ReasoningMode::Adaptive)
                    && let Some(display) = &reasoning.display
                {
                    let options = obj.entry("providerOptions").or_insert_with(|| json!({}));
                    merge_chat_json(
                        options,
                        json!({ "anthropic": {
                            "thinking": { "type": mode, "display": display },
                            "effort": effort,
                        }}),
                    );
                }
            }
            obj.insert("reasoning".into(), controls);
        } else {
            obj.insert("reasoning_effort".into(), json!(effort));
        }
    } else if structured_reasoning {
        if let Some(budget) = budget {
            obj.insert("reasoning".into(), json!({ "max_tokens": budget }));
        } else if mode.is_some_and(|mode| *mode != ReasoningMode::Disabled) {
            obj.insert("reasoning".into(), json!({ "enabled": true }));
        }
    }

    // OpenAI Chat defines no `thinking` parameter.
    if let Some(native) = native_thinking.filter(|_| dialect != ChatDialect::OpenAi) {
        obj.insert("thinking".into(), encode_native_thinking(native, reasoning));
    }
}

fn encode_native_thinking(native: &Map<String, Value>, reasoning: &ReasoningConfig) -> Value {
    let mut thinking = native.clone();
    thinking.retain(|key, _| !matches!(key.as_str(), "type" | "budget_tokens" | "display"));
    if reasoning.disabled() {
        thinking.insert("type".into(), json!("disabled"));
    } else if let Some(mode) = &reasoning.mode {
        thinking.insert("type".into(), json!(mode));
    }
    if let Some(budget) = reasoning.budget_tokens {
        thinking.insert("budget_tokens".into(), json!(budget));
    }
    if let Some(display) = &reasoning.display {
        thinking.insert("display".into(), json!(display));
    }
    Value::Object(thinking)
}

fn encode_response_format(format: &ResponseFormat) -> Value {
    match format {
        ResponseFormat::Text => json!({ "type": "text" }),
        ResponseFormat::JsonObject => json!({ "type": "json_object" }),
        ResponseFormat::JsonSchema { json_schema } => {
            let mut schema_obj = Map::new();
            schema_obj.insert("name".to_string(), Value::String(json_schema.name.clone()));
            schema_obj.insert("schema".to_string(), json_schema.schema.clone());
            if let Some(desc) = &json_schema.description {
                schema_obj.insert("description".to_string(), Value::String(desc.clone()));
            }
            if let Some(strict) = json_schema.strict {
                schema_obj.insert("strict".to_string(), Value::Bool(strict));
            }
            merge_chat_wire_extra(&mut schema_obj, &json_schema.extra_body);
            json!({
                "type": "json_schema",
                "json_schema": Value::Object(schema_obj),
            })
        }
    }
}
