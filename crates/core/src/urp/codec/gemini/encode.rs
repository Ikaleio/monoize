//! Writes a request.

use super::contents;
use super::generation::{self, Generation};
use super::names::{ProtoNames, fill};
use super::request::MODEL_PREFIX;
use super::write::Receiver;
use super::{ORIGIN, tools, unsupported};
use crate::urp::{
    Compact, Layout, Losses, Owner, PromptCache, Request, ServerHistory, Service, Tier, ToolSpec,
    Unsupported,
    codec::value::{Object, Put},
    codec::{Upstream, adapt},
};
use serde_json::{Map, Value, json};

pub fn encode_request(
    mut request: Request,
    upstream: &Upstream<'_>,
    losses: &mut Losses,
) -> Result<Value, Unsupported> {
    let native = request
        .native
        .as_ref()
        .is_some_and(|native| native.origin() == ORIGIN);
    // The provider finds the reusable part of a prompt by itself.
    adapt::translate_markers(&mut request, None, losses);
    if !native {
        adapt::fold_config_updates(&mut request, ORIGIN, upstream, losses);
        adapt::settle_message_markers(&mut request.input, ORIGIN);
        let nodes = std::mem::take(&mut request.input.nodes);
        request.input.nodes = adapt::join_reasoning(nodes);
        if let Some(what) = request.history.reference() {
            return Err(unsupported(what));
        }
    }
    write(request, upstream, native, losses)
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
        // The URL says whether the answer is a stream, and every stream reports usage.
        stream: _,
        stream_usage: _,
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
    let layout = layout
        .and_then(|native| native.into_layout(ORIGIN))
        .unwrap_or_default();
    if matches!(compaction, Some(Compact::Now { .. } | Compact::Window)) {
        return Err(unsupported("a request for a summary"));
    }
    for (present, name) in [
        (fallback.is_some(), "fallback"),
        (verbosity.is_some(), "verbosity"),
        (parallel_tool_calls == Some(false), "parallel_tool_calls"),
        (is_cache_controlled(&cache), "cache"),
        (compaction.is_some(), "compaction"),
        (background.is_some(), "background"),
        (moderation.is_some(), "moderation"),
        (session.is_some(), "session"),
        (user.is_some(), "user"),
        (!metadata.is_empty(), "metadata"),
    ] {
        if present {
            losses.add(Owner::Request, None, name);
        }
    }

    let mut object = Map::new();
    write_model(&model, &layout, &mut object);
    let receiver = Receiver::Provider {
        resolution: upstream.capabilities.supports_media_resolution,
    };
    let sign = !native && upstream.capabilities.requires_call_signatures;
    let conversation = contents::write(input, receiver, sign, losses)?;
    if !conversation.contents.is_empty() || !native || layout.get("contents").is_some() {
        object.put("contents", conversation.contents);
    }
    object.put_some("systemInstruction", conversation.system);
    let functions = tools
        .iter()
        .any(|tool| matches!(tool.spec, ToolSpec::Function { .. }));
    let tools = tools::write(tools, losses);
    if !tools.is_empty() {
        object.put("tools", tools);
    }
    let choice = tools::write_choice(tool_choice, &layout, functions, losses);
    object.put_some("toolConfig", choice);
    let generation = Generation {
        max_output_tokens,
        temperature,
        top_p,
        top_k,
        seed,
        presence_penalty,
        frequency_penalty,
        candidates,
        stop,
        logprobs,
        reasoning,
        output_modalities,
        image: image_generation,
        audio,
        response_format,
    };
    let none = Layout::default();
    let own = layout.nested(&layout.name("generationConfig"));
    let own = own.unwrap_or(&none);
    let config = generation::write(generation, own, native, upstream, losses)?;
    if !config.is_empty() {
        object.put("generationConfig", config);
    }
    write_service(service, &layout, &mut object, losses);
    write_history(history, native, &mut object, losses);
    write_identifier(safety_identifier, native, &mut object, losses);
    let mut body = fill(layout, object);
    body.extend(extra);
    Ok(Value::Object(body))
}

fn is_cache_controlled(cache: &PromptCache) -> bool {
    let PromptCache {
        // The provider places its own breakpoints.
        placement: _,
        ttl: _,
        key,
        retention,
        managed: _,
    } = cache;
    key.is_some() || retention.is_some()
}

/// The name belongs into the URL. A body only repeats it when the client did so.
fn write_model(model: &str, layout: &Layout, object: &mut Object) {
    if !layout.is_typed("model") {
        return;
    }
    let bare = model.strip_prefix(MODEL_PREFIX).unwrap_or(model);
    match layout.token("model", |name| name.starts_with(MODEL_PREFIX)) {
        Some(_) => object.put("model", format!("{MODEL_PREFIX}{bare}")),
        None => object.put("model", bare),
    }
}

fn write_service(service: Service, layout: &Layout, object: &mut Object, losses: &mut Losses) {
    let Service {
        tier,
        speed,
        region,
    } = service;
    if let Some(tier) = tier {
        let key = layout.name("serviceTier");
        let token = layout.token(&key, |name| Tier::read(ORIGIN, name) == tier);
        match token.or_else(|| tier.requested(ORIGIN)) {
            Some(name) => object.put("serviceTier", name),
            None => losses.add(Owner::Request, None, "service.tier"),
        }
    }
    if speed.is_some() {
        losses.add(Owner::Request, None, "service.speed");
    }
    if region.is_some() {
        losses.add(Owner::Request, None, "service.region");
    }
}

fn write_history(history: ServerHistory, native: bool, object: &mut Object, losses: &mut Losses) {
    let ServerHistory {
        // An encoder never gets here with one of these, see `ServerHistory::reference`.
        previous_id: _,
        conversation: _,
        prompt: _,
        cached_content,
        continuation,
        store,
    } = history;
    object.put_some("cachedContent", cached_content);
    object.put_some("continuationToken", continuation);
    if native {
        object.put_some("store", store);
    } else if store == Some(true) {
        losses.add(Owner::Request, None, "history.store");
    }
}

/// The value of a label is short and has few letters to choose from.
fn is_label(value: &str) -> bool {
    let allowed =
        |letter: char| letter.is_lowercase() || letter.is_numeric() || matches!(letter, '_' | '-');
    !value.is_empty() && value.chars().count() <= 63 && value.chars().all(allowed)
}

fn write_identifier(
    identifier: Option<String>,
    native: bool,
    object: &mut Object,
    losses: &mut Losses,
) {
    let Some(identifier) = identifier else { return };
    if native || is_label(&identifier) {
        object.put("labels", json!({"safety_identifier": identifier}));
    } else {
        losses.add(Owner::Request, None, "safety_identifier");
    }
}
