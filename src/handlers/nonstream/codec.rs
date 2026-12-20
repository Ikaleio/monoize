use super::*;
use crate::urp::capabilities::{CapabilityCatalog, ChatWirePaths, ResolvedModelCapabilities};
use crate::urp::compat::controls::{
    apply_cross_family_responses_controls, apply_sampling_constraints, thinking_active,
    validate_responses_controls,
};
use crate::urp::compat::extra_body::filter_extra_body_for_provider;
use crate::urp::compat::tools::{filter_tools_for_provider, map_web_search_tools_for_provider};
use crate::urp::encode::EncodeContext;

fn strip_orphaned_tool_calls(req: &mut urp::UrpRequest) {
    let answered: HashSet<String> = req
        .input
        .iter()
        .filter_map(|node| match node {
            urp::Node::ToolResult { call_id, .. } => Some(call_id.clone()),
            _ => None,
        })
        .collect();
    req.input.retain(|node| match node {
        urp::Node::ToolCall { call_id, .. } => answered.contains(call_id),
        _ => true,
    });
}

pub(in crate::handlers) fn encode_request_for_provider(
    req: &mut urp::UrpRequest,
    attempt: &MonoizeAttempt,
    downstream: DownstreamProtocol,
) -> AppResult<Value> {
    encode_request_for_provider_with_consume(req, attempt, downstream, false)
}

pub(in crate::handlers) fn encode_request_for_provider_with_consume(
    req: &mut urp::UrpRequest,
    attempt: &MonoizeAttempt,
    downstream: DownstreamProtocol,
    consume_input: bool,
) -> AppResult<Value> {
    validate_media_request_route(req, attempt)?;
    if attempt.provider_type == ProviderType::Responses {
        // Isolate upstream account state: never forward client-supplied
        // external `previous_response_id` or `conversation`. Default `store` to
        // `false` unless native Standard Responses explicitly requested `true`;
        // cross-family and Codex subscription backends stay stateless (`false`).
        req.extra_body.remove("previous_response_id");
        req.extra_body.remove("conversation");
        if attempt.responses.dialect == crate::monoize_routing::ResponsesDialect::Codex
            || !matches!(downstream, DownstreamProtocol::Responses)
        {
            req.extra_body
                .insert("store".to_string(), Value::Bool(false));
        } else {
            req.extra_body
                .entry("store".to_string())
                .or_insert(Value::Bool(false));
        }
        if attempt.responses.dialect == crate::monoize_routing::ResponsesDialect::Codex {
            // The subscription backend is streaming-only. Collect its terminal
            // response through the normal nonstream pipeline for JSON callers.
            req.stream = Some(true);
            retain_codex_stream_options(&mut req.extra_body);
        }
    }
    if matches!(downstream, DownstreamProtocol::Responses)
        && attempt.provider_type != ProviderType::Responses
    {
        req.extra_body.remove("store");
        req.extra_body.remove("conversation");
        req.extra_body.remove("previous_response_id");
    }
    if responses_history::is_managed(req) && attempt.provider_type != ProviderType::Responses {
        req.extra_body.remove("previous_response_id");
        req.extra_body.remove("store");
    }
    let Some((protocol, capabilities)) = attempt.resolved_capabilities() else {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "provider_type_not_supported",
            "decision channels serve only decision endpoints",
        ));
    };
    encode_upstream_request_with_consume(
        req,
        UpstreamEncodeParams {
            protocol,
            logical_model: &attempt.logical_model,
            chat_dialect: attempt.chat_dialect,
            extra_fields_whitelist: &attempt.extra_fields_whitelist,
            downstream: Some(downstream),
            encoding: UpstreamEncoding {
                upstream_model: &attempt.upstream_model,
                catalog: &attempt.snapshot.catalog,
                capabilities,
                runtime: attempt.runtime(),
            },
            consume_input,
        },
    )
}

/// Codex `stream_options` carries only `reasoning_summary_delivery`; the other
/// members are HTTP stream controls that the subscription backend does not take.
fn retain_codex_stream_options(extra_body: &mut HashMap<String, Value>) {
    let keep = match extra_body.get_mut("stream_options") {
        Some(Value::Object(options)) => {
            options.retain(|name, _| name == "reasoning_summary_delivery");
            !options.is_empty()
        }
        _ => false,
    };
    if !keep {
        extra_body.remove("stream_options");
    }
}

#[derive(Clone, Copy)]
pub(in crate::handlers) struct UpstreamEncoding<'a> {
    pub upstream_model: &'a str,
    pub catalog: &'a CapabilityCatalog,
    pub capabilities: &'a ResolvedModelCapabilities,
    pub runtime: &'a MonoizeRuntimeConfig,
}

pub(in crate::handlers) fn encode_upstream_request(
    req: &mut urp::UrpRequest,
    protocol: urp::ProviderProtocol,
    logical_model: &str,
    chat_dialect: urp::encode::openai_chat::ChatDialect,
    extra_fields_whitelist: &[String],
    downstream: Option<DownstreamProtocol>,
    encoding: UpstreamEncoding<'_>,
) -> AppResult<Value> {
    encode_upstream_request_with_consume(
        req,
        UpstreamEncodeParams {
            protocol,
            logical_model,
            chat_dialect,
            extra_fields_whitelist,
            downstream,
            encoding,
            consume_input: false,
        },
    )
}

struct UpstreamEncodeParams<'a> {
    protocol: urp::ProviderProtocol,
    logical_model: &'a str,
    chat_dialect: urp::encode::openai_chat::ChatDialect,
    extra_fields_whitelist: &'a [String],
    downstream: Option<DownstreamProtocol>,
    encoding: UpstreamEncoding<'a>,
    consume_input: bool,
}

fn normalize_request_for_upstream(
    req: &mut urp::UrpRequest,
    params: &UpstreamEncodeParams<'_>,
    ctx: &EncodeContext<'_>,
) -> AppResult<()> {
    let protocol = params.protocol;
    let downstream = params.downstream;
    let logical_model = params.logical_model;
    let encoding = params.encoding;
    let same_family = ctx.same_family;
    let caps = encoding.capabilities;
    if matches!(downstream, Some(DownstreamProtocol::Gemini))
        && !same_family
        && req.image_generation.is_none()
        && req.output_modalities.is_none()
        && (req.input.iter().any(
            |node| matches!(node, urp::Node::Image { metadata, .. } if metadata.generated_image),
        ) || encoding
            .catalog
            .resolve(urp::ProviderProtocol::Gemini, None, logical_model, None)
            .capabilities
            .image_output)
    {
        req.image_generation = Some(Default::default());
        req.output_modalities = Some(vec!["text".into(), "image".into()]);
    }
    if protocol != urp::ProviderProtocol::Gemini
        && let Some(task) = req
            .image_generation
            .as_ref()
            .and_then(|o| o.task.as_deref())
            .filter(|task| *task != "TASK_UNSPECIFIED")
    {
        return Err(upstream_encode_error(
            "unsupported_image_task",
            urp::media::MediaError::TargetCapability(format!(
                "Image task {task} requires a Gemini upstream"
            )),
        ));
    }
    if matches!(downstream, Some(DownstreamProtocol::Gemini))
        && matches!(
            protocol,
            urp::ProviderProtocol::OpenaiImage
                | urp::ProviderProtocol::OpenrouterImage
                | urp::ProviderProtocol::Replicate
        )
    {
        urp::image_generation::prepare_image_edit_history(&mut req.input);
    }
    if matches!(downstream, Some(DownstreamProtocol::Gemini))
        && protocol == urp::ProviderProtocol::Replicate
    {
        req.extra_body.remove("generationConfig");
    }
    filter_extra_body_for_provider(req, protocol, same_family, params.extra_fields_whitelist);
    if protocol == urp::ProviderProtocol::Responses && downstream.is_some() && !same_family {
        apply_cross_family_responses_controls(req, ctx.effective_budget_tiers());
    }
    if !same_family {
        apply_sampling_constraints(req, caps, false, thinking_active(req, caps));
    }
    filter_tools_for_provider(req, protocol, same_family, ctx.tool_rules);
    validate_responses_controls(req, protocol)
        .map_err(|error| upstream_encode_error("invalid_request", error))?;
    if protocol == urp::ProviderProtocol::Responses
        && req.image_generation.is_some()
        && if logical_model == encoding.upstream_model {
            caps.responses_image_tool_model_passthrough
        } else {
            encoding
                .catalog
                .resolve(protocol, None, logical_model, None)
                .capabilities
                .responses_image_tool_model_passthrough
        }
    {
        for tool in req
            .tools
            .iter_mut()
            .flatten()
            .filter(|tool| tool.tool_type == "image_generation")
        {
            if !tool.extra_body.contains_key("model")
                && let Some(config) = tool.config.get_or_insert_with(|| json!({})).as_object_mut()
            {
                config
                    .entry("model")
                    .or_insert_with(|| json!(logical_model));
            }
        }
    }
    strip_orphaned_tool_calls(req);
    Ok(())
}

fn encode_upstream_request_with_consume(
    req: &mut urp::UrpRequest,
    params: UpstreamEncodeParams<'_>,
) -> AppResult<Value> {
    let same_family = params
        .downstream
        .is_some_and(|d| d.protocol() == params.protocol);
    let ctx = EncodeContext {
        capabilities: params.encoding.capabilities,
        same_family,
        budget_tiers: &params.encoding.runtime.reasoning_budget_tiers,
        tool_rules: &params.encoding.runtime.protocol_tool_rules,
    };
    normalize_request_for_upstream(req, &params, &ctx)?;
    let model = req.model.clone();
    let consume_input = params.consume_input;
    use urp::ProviderProtocol::*;
    let value = match params.protocol {
        Responses => urp::encode::openai_responses::encode_request_with_context_consuming(
            req,
            &model,
            &ctx,
            consume_input,
        )
        .map_err(|error| upstream_encode_error("unsupported_media", error))?,
        ChatCompletion => urp::encode::openai_chat::encode_request_with_context_consuming(
            req,
            &model,
            params.chat_dialect,
            &ctx,
            consume_input,
        )
        .map_err(|error| upstream_encode_error(error.code, error.error))?,
        Messages => urp::encode::anthropic::encode_request_with_context_consuming(
            req,
            &model,
            &ctx,
            consume_input,
        )
        .map_err(|error| upstream_encode_error("invalid_request", error))?,
        Gemini => urp::encode::gemini::encode_request_with_context_consuming(
            req,
            &model,
            &ctx,
            consume_input,
        )
        .map_err(|error| upstream_encode_error("unsupported_media", error))?,
        OpenaiImage => urp::encode::openai_image::encode_request_checked(req, &model)
            .map_err(|error| upstream_encode_error("invalid_request", error))?,
        OpenrouterImage => urp::encode::openrouter_image::encode_request(req, &model)
            .map_err(|error| upstream_encode_error("unsupported_media", error))?,
        Replicate => urp::encode::replicate::encode_request(req, &model)
            .map_err(|error| upstream_encode_error("unsupported_media", error))?,
    };
    Ok(value)
}

pub(in crate::handlers) fn upstream_encode_error(
    code: &str,
    error: urp::media::MediaError,
) -> AppError {
    let target_capability = matches!(error, urp::media::MediaError::TargetCapability(_));
    let mut err = AppError::new(StatusCode::BAD_REQUEST, code, String::from(error));
    err.target_capability = target_capability;
    err
}

pub(in crate::handlers) fn decode_response_from_provider(
    provider_type: ProviderType,
    value: &Value,
    model: &str,
    mask_sensitive_info: bool,
    request: &urp::UrpRequest,
    chat_wire_paths: Option<&ChatWirePaths>,
) -> AppResult<urp::UrpResponse> {
    if provider_type == ProviderType::ChatCompletion
        && let Some(error) = embedded_chat_completion_error(value)
    {
        let mut app_error = embedded_chat_completion_error_to_app(error, mask_sensitive_info);
        app_error.reported_error = upstream::UpstreamErrorFields::from_json(error);
        return Err(app_error);
    }
    if provider_type == ProviderType::ChatCompletion
        && chat_completion_finish_reason_is_error(value)
    {
        return Err(AppError::new(
            StatusCode::BAD_GATEWAY,
            "upstream_chat_error",
            "upstream Chat Completions response terminated with finish_reason=error",
        )
        .with_type("server_error"));
    }
    let mut decoded = match provider_type {
        ProviderType::Responses => urp::decode::openai_responses::decode_response(value),
        ProviderType::ChatCompletion => {
            urp::decode::openai_chat::decode_response(value, chat_wire_paths)
        }
        ProviderType::Messages => urp::decode::anthropic::decode_response(value),
        ProviderType::Gemini => urp::decode::gemini::decode_response(value),
        ProviderType::OpenaiImage | ProviderType::OpenrouterImage => {
            urp::decode::openai_image::decode_response(value, model)
        }
        ProviderType::Replicate => urp::decode::replicate::decode_response(value),
        ProviderType::SystemOne | ProviderType::OpenaiDecisions => {
            Err("decision channels serve only decision endpoints".to_string())
        }
    }
    .map_err(|e| AppError::new(StatusCode::BAD_GATEWAY, "invalid_upstream_response", e))?;
    if matches!(provider_type, ProviderType::Messages | ProviderType::Gemini) {
        restore_messages_custom_tool_calls(request, &mut decoded);
    }
    if provider_type == ProviderType::ChatCompletion
        && let Some(mime) = request
            .extra_body
            .get("audio")
            .and_then(|v| v.get("format"))
            .and_then(Value::as_str)
            .and_then(urp::media::audio_mime_for_format)
    {
        for node in &mut decoded.output {
            if let urp::Node::Audio {
                source: urp::AudioSource::Base64 { media_type, .. },
                ..
            } = node
                && media_type == "audio/unknown"
            {
                *media_type = mime.into();
            }
        }
    }
    let aliases = tool_namespace_aliases(request);
    for node in &mut decoded.output {
        restore_tool_namespace_node(node, &aliases);
    }
    Ok(decoded)
}

fn embedded_chat_completion_error(value: &Value) -> Option<&Value> {
    value
        .get("error")
        .filter(|error| !error.is_null())
        .or_else(|| {
            value
                .get("choices")
                .and_then(Value::as_array)
                .and_then(|choices| choices.first())
                .and_then(|choice| choice.get("error"))
                .filter(|error| !error.is_null())
        })
}

fn chat_completion_finish_reason_is_error(value: &Value) -> bool {
    value
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|choices| choices.first())
        .and_then(|choice| choice.get("finish_reason"))
        .and_then(Value::as_str)
        == Some("error")
}

fn embedded_chat_completion_error_to_app(error: &Value, mask_sensitive_info: bool) -> AppError {
    let message = error
        .get("message")
        .and_then(Value::as_str)
        .or_else(|| error.as_str())
        .filter(|message| !message.is_empty())
        .unwrap_or("upstream Chat Completions response terminated with an error");
    let metadata = error.get("metadata").and_then(Value::as_object);
    let upstream_code = error.get("code").and_then(json_scalar_string).or_else(|| {
        metadata
            .and_then(|metadata| metadata.get("provider_code"))
            .and_then(json_scalar_string)
    });
    let upstream_status = error
        .get("code")
        .and_then(Value::as_u64)
        .filter(|status| (400..=599).contains(status))
        .and_then(|status| StatusCode::from_u16(status as u16).ok());
    let upstream_type = error.get("type").and_then(json_scalar_string).or_else(|| {
        metadata
            .and_then(|metadata| metadata.get("error_type"))
            .and_then(json_scalar_string)
    });
    let upstream_param = error
        .get("param")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string);

    // SAN-4: the embedded message is upstream-controlled free text — the
    // client sees the masked form while the raw text stays admin-readable
    // via `internal_message`. SAN-CFG5 item 1: masking off disables `MASK`.
    AppError::new(
        StatusCode::BAD_GATEWAY,
        "upstream_chat_error",
        crate::error_sanitize::maybe_mask_sensitive_text(message, mask_sensitive_info),
    )
    .with_internal_message(crate::error_sanitize::truncate_error_detail(message))
    .with_type("server_error")
    .with_upstream_error(
        upstream_status,
        upstream_code,
        upstream_type,
        upstream_param,
    )
}

fn json_scalar_string(value: &Value) -> Option<String> {
    match value {
        Value::String(value) if !value.is_empty() => Some(value.clone()),
        Value::Number(value) => Some(value.to_string()),
        _ => None,
    }
}

/// STR3t: request controls a synthesized Responses object must echo on this attempt.
pub(in crate::handlers) fn responses_request_echo_for_attempt(
    req: &urp::UrpRequest,
    attempt: &MonoizeAttempt,
    downstream: DownstreamProtocol,
) -> Option<Value> {
    (matches!(downstream, DownstreamProtocol::Responses)
        && attempt.provider_type != ProviderType::Responses)
        .then(|| {
            let mut effective = urp::encode::openai_responses::clone_for_request_echo(req);
            // The echo speaks Responses, so a mapped upstream web search projects back.
            map_web_search_tools_for_provider(
                &mut effective,
                urp::ProviderProtocol::Responses,
                &attempt.runtime().protocol_tool_rules,
            );
            let supports_explicit_cache_breakpoints = attempt
                .snapshot
                .catalog
                .resolve(urp::ProviderProtocol::Responses, None, &req.model, None)
                .capabilities
                .supports_explicit_cache_breakpoints;
            urp::encode::openai_responses::response_request_echo(
                effective,
                supports_explicit_cache_breakpoints,
            )
        })
}

pub(in crate::handlers) fn encode_response_for_downstream(
    downstream: DownstreamProtocol,
    resp: &urp::UrpResponse,
    logical_model: &str,
) -> AppResult<Value> {
    encode_response_for_downstream_with_wire(
        downstream,
        resp,
        logical_model,
        &urp::wire_options::ResolvedDownstreamWire::default(),
    )
}

pub(in crate::handlers) fn encode_response_for_downstream_with_wire(
    downstream: DownstreamProtocol,
    resp: &urp::UrpResponse,
    logical_model: &str,
    wire: &urp::wire_options::ResolvedDownstreamWire,
) -> AppResult<Value> {
    let needs_shaping = wire.strip_encrypted_reasoning
        || wire.assistant_images_to_markdown
        || wire.strip_converted_assistant_images
        || (downstream == DownstreamProtocol::Responses && wire.responses_content_to_summary)
        || (downstream == DownstreamProtocol::ChatCompletions
            && wire.chat_reasoning_wire
                == urp::wire_options::DownstreamChatReasoningWire::ThinkXml);
    let mut shaped;
    let target = if needs_shaping {
        shaped = resp.clone();
        urp::wire_options::shape_response_for_downstream_wire(&mut shaped, downstream, wire);
        &shaped
    } else {
        resp
    };
    match downstream {
        DownstreamProtocol::Responses => {
            urp::encode::openai_responses::encode_response_checked(target, logical_model)
        }
        DownstreamProtocol::ChatCompletions => urp::encode::openai_chat::encode_response_with_wire(
            target,
            logical_model,
            wire.chat_reasoning_wire,
        ),
        DownstreamProtocol::AnthropicMessages => {
            urp::encode::anthropic::encode_response_checked(target, logical_model)
        }
        DownstreamProtocol::Gemini => {
            urp::encode::gemini::encode_response_checked(target, logical_model)
        }
    }
    .map_err(|message| AppError::new(StatusCode::BAD_GATEWAY, "unsupported_output_media", message))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::urp::encode::openai_chat::ChatDialect;

    #[test]
    fn sampling_conflicts_strip_cross_protocol_and_preserve_same_protocol() {
        let model = "claude-opus-5-5";
        let catalog = CapabilityCatalog::builtin();
        let resolution = catalog.resolve(urp::ProviderProtocol::Messages, None, model, None);
        let runtime = MonoizeRuntimeConfig::default();
        let encoding = UpstreamEncoding {
            upstream_model: model,
            catalog: &catalog,
            capabilities: &resolution.capabilities,
            runtime: &runtime,
        };

        let mut cross = urp::decode::openai_chat::decode_request(&json!({
            "model": model,
            "messages": [{"role": "user", "content": "hi"}],
            "reasoning_effort": "high",
            "temperature": 0.7,
            "top_p": 0.9,
            "top_k": 40,
        }))
        .unwrap();
        let encoded = encode_upstream_request(
            &mut cross,
            urp::ProviderProtocol::Messages,
            model,
            ChatDialect::Generic,
            &[],
            Some(DownstreamProtocol::ChatCompletions),
            encoding,
        )
        .unwrap();
        assert_eq!(encoded["thinking"]["type"], "adaptive");
        for field in ["temperature", "top_p", "top_k"] {
            assert!(
                encoded.get(field).is_none(),
                "unexpected {field}: {encoded}"
            );
        }

        let native = json!({
            "model": model,
            "max_tokens": 1024,
            "messages": [{"role": "user", "content": "hi"}],
            "thinking": {"type": "adaptive"},
            "temperature": 0.7,
            "top_p": 0.9,
            "top_k": 40,
        });
        for native_thinking in [true, false] {
            let mut same = urp::decode::anthropic::decode_request(&native).unwrap();
            if !native_thinking {
                same.reasoning
                    .as_mut()
                    .unwrap()
                    .extra_body
                    .remove(urp::MESSAGES_THINKING_CONFIG_EXTRA_KEY);
            }
            let encoded = encode_upstream_request(
                &mut same,
                urp::ProviderProtocol::Messages,
                model,
                ChatDialect::Generic,
                &[],
                Some(DownstreamProtocol::AnthropicMessages),
                encoding,
            )
            .unwrap();
            for field in ["thinking", "temperature", "top_p", "top_k"] {
                assert_eq!(
                    encoded[field], native[field],
                    "{field} (native thinking: {native_thinking})"
                );
            }
        }
    }
}
