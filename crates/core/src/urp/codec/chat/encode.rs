//! Writes a request.

use super::request::{LIMITS, OPTIONS, SEEDS, USERS};
use super::{Form, ORIGIN, controls, conversation, is_aggregator, tools, unsupported};
use crate::urp::{
    AudioOutput, CacheBreakpoint, CachePlacement, ChatDialect, Compact, Fallback,
    ImageGenerationOptions, Layout, LogprobConfig, Losses, Modality, Owner, PromptCache, Protocol,
    Request, ResponseFormat, ServerHistory, Service, Spelling, Unsupported,
    capabilities::{MaxTokensField, ResolvedModelCapabilities, merge_chat_json},
    codec::openai::{write_prompt_cache, write_tier},
    codec::schema::json_schema,
    codec::value::{Object, Put},
    codec::{Upstream, adapt, write_cache_control},
};
use serde_json::{Map, Value, json};

pub fn encode_request(
    mut request: Request,
    upstream: &Upstream<'_>,
    losses: &mut Losses,
) -> Result<Value, Unsupported> {
    let origin = request.native.as_ref().map(|native| native.origin());
    let native = origin == Some(ORIGIN);
    if !native {
        adapt::fold_config_updates(&mut request, ORIGIN, upstream, losses);
        if upstream.dialect != ChatDialect::Vercel {
            adapt::settle_message_markers(&mut request.input, ORIGIN);
        }
        adapt::assign_call_ids(&mut request.input.nodes, |id| !id.is_empty());
        if let Some(what) = request.history.reference() {
            return Err(unsupported(what));
        }
        translate_controls(&mut request, origin, upstream);
    }
    write(request, upstream, native, losses)
}

/// Says what another protocol leaves unsaid, but this one has to be told.
fn translate_controls(request: &mut Request, origin: Option<Protocol>, upstream: &Upstream<'_>) {
    if let Some(ResponseFormat::JsonSchema { name, strict, .. }) = &mut request.response_format {
        name.get_or_insert_with(|| "response".to_owned());
        // Messages and Gemini hold every answer to its schema.
        if origin != Some(Protocol::Responses) {
            strict.get_or_insert(true);
        }
    }
    if let Some(LogprobConfig {
        enabled,
        top: Some(_),
    }) = &mut request.logprobs
    {
        enabled.get_or_insert(true);
    }
    if request.image_generation.is_some() && request.output_modalities.is_empty() {
        request.output_modalities = vec![Modality::Text, Modality::Image];
    }
    let mut marked = false;
    request.each_marker(&mut |marker| marked |= marker.is_some());
    let explicit = upstream.capabilities.supports_explicit_cache_breakpoints;
    if upstream.dialect == ChatDialect::OpenAi && explicit && marked {
        // The provider would add markers of its own.
        request
            .cache
            .placement
            .get_or_insert(CachePlacement::Explicit);
    }
}

fn write(
    request: Request,
    upstream: &Upstream<'_>,
    native: bool,
    losses: &mut Losses,
) -> Result<Value, Unsupported> {
    let Request {
        model,
        fallback,
        input,
        history,
        stream,
        stream_usage,
        candidates,
        max_output_tokens,
        temperature,
        top_p,
        top_k,
        seed,
        presence_penalty,
        frequency_penalty,
        stop,
        logprobs,
        reasoning,
        verbosity,
        response_format,
        output_modalities,
        image_generation,
        audio,
        tools,
        tool_choice,
        parallel_tool_calls,
        cache,
        service,
        compaction,
        context_edits: _, // Already applied to the input.
        background,
        moderation,
        session,
        user,
        safety_identifier,
        metadata,
        extra,
        native: layout,
    } = request;
    let mut layout = layout
        .and_then(|native| native.into_layout(ORIGIN))
        .unwrap_or_default();
    let dialect = upstream.dialect;
    let form = Form::upstream(upstream, &model);
    let aggregator = is_aggregator(dialect);
    let routes = matches!(dialect, ChatDialect::Generic | ChatDialect::OpenRouter);
    let messages = conversation::write(input, &form, losses)?;
    let mut object = Map::new();
    let selection = tools::Selection {
        tools,
        choice: tool_choice,
        parallel: parallel_tool_calls,
        form,
    };
    tools::write_all(selection, &layout, &mut object, losses)?;
    object.put("model", model);
    object.put("messages", messages);
    object.put_some("stream", stream);
    object.put_some("n", candidates);
    let limit = limit_name(&layout, dialect, upstream.capabilities);
    object.put_some(limit, max_output_tokens);
    for (key, number) in [
        ("temperature", temperature),
        ("top_p", top_p),
        ("presence_penalty", presence_penalty),
        ("frequency_penalty", frequency_penalty),
    ] {
        object.put_some(key, number.map(Value::Number));
    }
    object.put_some(name_of(SEEDS, &layout, dialect), seed);
    write_stop(stop, &layout, &mut object);
    if let Some(LogprobConfig { enabled, top }) = logprobs {
        object.put_some("logprobs", enabled);
        object.put_some("top_logprobs", top);
    }
    object.put_some("verbosity", verbosity);
    object.put_some(
        "response_format",
        response_format.map(write_response_format),
    );
    let top_k = top_k.map(Value::Number);
    put_known("top_k", top_k, routes, &mut object, losses);
    put_known("session_id", session, aggregator, &mut object, losses);
    let shows = reasoning.as_ref().is_some_and(controls::wants_words);
    if let Some(reasoning) = reasoning {
        controls::write(reasoning, &layout, upstream, &mut object, losses)?;
    }
    write_modalities(output_modalities, native, &mut object);
    write_image_config(image_generation, &layout, routes, &mut object, losses);
    object.put_some("audio", audio.map(write_audio));
    write_cache(cache, dialect, &layout, &mut object, losses);
    write_service(service, &layout, &mut object, losses);
    write_fallback(fallback, dialect, &layout, &mut object, losses);
    write_jobs(compaction, background, losses)?;
    write_stored(history, metadata, native, &mut object, losses);
    object.put_some("moderation", moderation);
    object.put_some(name_of(USERS, &layout, dialect), user);
    object.put_some("safety_identifier", safety_identifier);
    write_stream_options(stream, stream_usage, upstream.capabilities, &mut object);
    let mut body = Value::Object(std::mem::take(&mut layout).fill(object));
    if let Some(overlay) = &upstream.capabilities.chat_reasoning_summary_request
        && shows
    {
        merge_chat_json(&mut body, overlay.clone());
    }
    if let Value::Object(body) = &mut body {
        body.extend(extra);
    }
    Ok(body)
}

fn write_image_config(
    options: Option<ImageGenerationOptions>,
    layout: &Layout,
    routes: bool,
    object: &mut Object,
    losses: &mut Losses,
) {
    if let Some(options) = options {
        let config = write_image_options(options, losses);
        let known = !config.is_empty() || layout.is_typed("image_config");
        put_known(
            "image_config",
            known.then_some(config),
            routes,
            object,
            losses,
        );
    }
}

/// A client may send a single text instead of a list.
fn write_stop(stop: Vec<String>, layout: &Layout, object: &mut Object) {
    match <[String; 1]>::try_from(stop) {
        Ok([stop]) if layout.spelling("stop") == Some(&Spelling::Plain) => object.put("stop", stop),
        Ok(stop) => object.put("stop", stop.to_vec()),
        Err(stop) if !stop.is_empty() => object.put("stop", stop),
        Err(_) => {}
    }
}

/// Text alone is what every model answers with, and some providers do not know the member.
fn write_modalities(modalities: Vec<Modality>, native: bool, object: &mut Object) {
    if modalities
        .iter()
        .any(|kind| native || *kind != Modality::Text)
    {
        let names: Vec<&str> = modalities.iter().map(Modality::as_str).collect();
        object.put("modalities", names);
    }
}

fn write_audio(audio: AudioOutput) -> Object {
    let AudioOutput { format, voice } = audio;
    let mut object = Map::new();
    object.put_some("format", format);
    object.put_some("voice", voice);
    object
}

/// Chat stores a completion for evaluation and cannot continue it. It accepts metadata only with
/// such a completion.
fn write_stored(
    history: ServerHistory,
    metadata: Object,
    native: bool,
    object: &mut Object,
    losses: &mut Losses,
) {
    // An earlier check refused every reference to stored content.
    let ServerHistory { store, .. } = history;
    if native {
        object.put_some("store", store);
        if !metadata.is_empty() {
            object.put("metadata", metadata);
        }
        return;
    }
    for (present, path) in [
        (store == Some(true), "history.store"),
        (!metadata.is_empty(), "metadata"),
    ] {
        if present {
            losses.add(Owner::Request, None, path);
        }
    }
}

fn put_known(
    key: &str,
    value: Option<impl Into<Value>>,
    known: bool,
    object: &mut Object,
    losses: &mut Losses,
) {
    match value {
        Some(value) if known => object.put(key, value),
        Some(_) => losses.add(Owner::Request, None, key),
        None => {}
    }
}

/// The name that the client used, as long as the upstream knows it.
fn name_of(names: [&'static str; 2], layout: &Layout, dialect: ChatDialect) -> &'static str {
    let own =
        dialect == ChatDialect::Generic || (dialect == ChatDialect::DeepSeek && names == USERS);
    names[usize::from(own && layout.is_typed(names[1]))]
}

fn limit_name(
    layout: &Layout,
    dialect: ChatDialect,
    capabilities: &ResolvedModelCapabilities,
) -> &'static str {
    let field = &capabilities.max_tokens_field;
    let known = match field {
        MaxTokensField::MaxCompletionTokens => LIMITS[0],
        MaxTokensField::MaxTokens => LIMITS[1],
    };
    if dialect == ChatDialect::DeepSeek && known == LIMITS[1] {
        return known;
    }
    let native = LIMITS.into_iter().find(|key| layout.is_typed(key));
    native.unwrap_or(known)
}

fn write_response_format(format: ResponseFormat) -> Value {
    match format {
        ResponseFormat::Text => json!({"type": "text"}),
        ResponseFormat::JsonObject => json!({"type": "json_object"}),
        ResponseFormat::JsonSchema {
            name,
            description,
            schema,
            strict,
        } => {
            let mut inner = Map::new();
            inner.put_some("name", name);
            inner.put_some("description", description);
            inner.put("schema", json_schema(schema));
            inner.put_some("strict", strict);
            json!({"type": "json_schema", "json_schema": inner})
        }
    }
}

fn write_image_options(options: ImageGenerationOptions, losses: &mut Losses) -> Object {
    let mut config = Map::new();
    config.put_some("aspect_ratio", options.aspect_ratio.as_deref());
    config.put_some("image_size", options.resolution.as_deref());
    let other = ImageGenerationOptions {
        aspect_ratio: options.aspect_ratio.clone(),
        resolution: options.resolution.clone(),
        ..ImageGenerationOptions::default()
    };
    if options != other {
        losses.add(Owner::Request, None, "image_generation");
    }
    config
}

fn write_cache(
    cache: PromptCache,
    dialect: ChatDialect,
    layout: &Layout,
    object: &mut Object,
    losses: &mut Losses,
) {
    let implicit = cache.placement == Some(CachePlacement::Implicit);
    let native = match dialect {
        ChatDialect::Generic => layout.is_typed("cache_control"),
        ChatDialect::OpenRouter => layout.is_typed("cache_control") || (implicit && cache.managed),
        _ => false,
    };
    if native {
        let marker = CacheBreakpoint {
            ttl: cache.ttl.clone(),
            managed: false,
        };
        if implicit {
            object.put("cache_control", write_cache_control(&marker));
        }
        let rest = PromptCache {
            placement: None,
            ttl: None,
            ..cache
        };
        write_prompt_cache(rest, false, object);
        return;
    }
    let known = dialect == ChatDialect::OpenAi && layout.is_empty();
    let explicit = cache.placement == Some(CachePlacement::Explicit);
    let native = layout.is_typed("prompt_cache_options");
    if !native && !known && (cache.ttl.is_some() || explicit) {
        losses.add(Owner::Request, None, "cache");
    }
    write_prompt_cache(cache, native || (known && explicit), object);
}

fn write_service(service: Service, layout: &Layout, object: &mut Object, losses: &mut Losses) {
    let Service {
        tier,
        speed,
        region,
    } = service;
    write_tier(ORIGIN, tier, layout, object, losses);
    for (present, path) in [
        (speed.is_some(), "service.speed"),
        (region.is_some(), "service.region"),
    ] {
        if present {
            losses.add(Owner::Request, None, path);
        }
    }
}

fn write_fallback(
    fallback: Option<Fallback>,
    dialect: ChatDialect,
    layout: &Layout,
    object: &mut Object,
    losses: &mut Losses,
) {
    let gateway = layout
        .nested(OPTIONS)
        .and_then(|options| options.nested("gateway"));
    let in_options = dialect != ChatDialect::OpenRouter
        && gateway.is_some_and(|gateway| gateway.is_typed("models"));
    match fallback {
        Some(Fallback::Models(models)) if is_aggregator(dialect) => {
            let names: Vec<String> = models.into_iter().map(|entry| entry.model).collect();
            if in_options {
                let options = object.entry(OPTIONS).or_insert_with(|| json!({}));
                options["gateway"] = json!({"models": names});
            } else {
                object.put("models", names);
            }
        }
        Some(_) => losses.add(Owner::Request, None, "fallback"),
        None => {}
    }
}

/// Chat only answers while the client waits, and it never shortens the conversation.
fn write_jobs(
    compaction: Option<Compact>,
    background: Option<bool>,
    losses: &mut Losses,
) -> Result<(), Unsupported> {
    if background.is_some() {
        losses.add(Owner::Request, None, "background");
    }
    match compaction {
        Some(Compact::Now { .. } | Compact::Window) => {
            return Err(unsupported("a request for a summary"));
        }
        Some(Compact::At { .. }) => losses.add(Owner::Request, None, "compaction"),
        None => {}
    }
    Ok(())
}

/// Every stream has to report its usage, because the gateway bills by it. Without a stream, the
/// provider can report the mistake of the client.
fn write_stream_options(
    stream: Option<bool>,
    asked: Option<bool>,
    capabilities: &ResolvedModelCapabilities,
    object: &mut Object,
) {
    let include = match stream {
        Some(true) => capabilities.stream_options_include_usage.then_some(true),
        _ => asked,
    };
    if let Some(include) = include {
        object.put("stream_options", json!({"include_usage": include}));
    }
}
