//! Writes a request.

use super::ids::is_identifier;
use super::request::{ENCRYPTED, LOGPROBS, OLD_SUMMARY, TRIGGER};
use super::{ORIGIN, conversation, image_tool, tools, typed, unsupported};
use crate::urp::{
    CachePlacement, Compact, Effort, Kind, Layout, LogprobConfig, Losses, Modality, Node, Owner,
    Protocol, ReasoningConfig, ReasoningMode, Request, ResponseFormat, Role, ServerHistory,
    Service, Tier, Unsupported,
    capabilities::{DisabledThinkingWire, ReasoningStyle},
    codec::effort::{effort_for, supported},
    codec::openai::{write_prompt_cache, write_reasoning_config, write_tier},
    codec::value::{Object, Put},
    codec::{Upstream, adapt},
};
use serde_json::{Map, Value, json};

const MARKER_TTLS: [&str; 2] = ["30m", "12h"];

pub fn encode_request(
    mut request: Request,
    upstream: &Upstream<'_>,
    losses: &mut Losses,
) -> Result<Value, Unsupported> {
    let native = request
        .native
        .as_ref()
        .is_some_and(|native| native.origin() == ORIGIN);
    if !native {
        adapt::fold_config_updates(&mut request, ORIGIN, upstream, losses);
        adapt::settle_message_markers(&mut request.input, ORIGIN);
        translate_cache(&mut request, upstream, losses);
        request.input.nodes = adapt::join_reasoning(std::mem::take(&mut request.input.nodes));
        if let Some(what) = request.history.reference() {
            return Err(unsupported(what));
        }
        image_tool::prepare(&mut request, losses)?;
        translate_reasoning(&mut request, upstream, losses);
        if upstream.capabilities.supports_priority
            && request.service.speed.as_deref() == Some("fast")
            && matches!(
                request.service.tier,
                None | Some(Tier::Auto | Tier::Priority)
            )
        {
            request.service.tier = Some(Tier::Priority);
            request.service.speed = None;
        }
        // The client has no way to continue a stored response.
        request.history.store.get_or_insert(false);
    }
    if !native || request.input.iter().any(has_foreign_call_id) {
        adapt::assign_call_ids(&mut request.input.nodes, is_identifier);
    }
    write(request, native, losses)
}

/// The answer of another vendor can have put such an id into the history of any client.
fn has_foreign_call_id(node: &Node) -> bool {
    let id = match &node.kind {
        Kind::ToolCall(call) => &call.call_id,
        Kind::ToolResult(result) => &result.call_id,
        _ => &None,
    };
    id.as_deref().is_some_and(|id| !is_identifier(id))
}

/// Fits the cache options of another protocol to the lifetimes of this one and to the model.
fn translate_cache(request: &mut Request, upstream: &Upstream<'_>, losses: &mut Losses) {
    let explicit = upstream.capabilities.supports_explicit_cache_breakpoints;
    let messages = request
        .native
        .as_ref()
        .is_some_and(|n| n.origin() == Protocol::Messages);
    if messages
        && request.cache.key.is_none()
        && let Some(identity) = request.session_id().or(request.user.as_deref())
        && (request.cache.placement.is_some()
            || request.tools.iter().any(|t| t.cache.is_some())
            || request.input.iter().any(|n| n.cache.is_some()))
    {
        // Markers move and tools can be discovered on later turns. Neither should move the
        // conversation to a different cache shard. A TTL in Messages is not a 24h opt-in.
        let id = xxhash_rust::xxh3::xxh3_128(identity.as_bytes());
        request.cache.key = Some(format!("mzpc_{id:032x}"));
    }
    adapt::translate_markers(request, explicit.then_some(&MARKER_TTLS), losses);
    place_markers(request, losses);
    if messages && explicit && has_marker(request) {
        // Messages caches only what the client marks. This provider would add its own markers.
        let placement = &mut request.cache.placement;
        placement.get_or_insert(CachePlacement::Explicit);
    }
    let cache = &mut request.cache;
    let marks = cache.placement == Some(CachePlacement::Explicit);
    let lost = marks && !explicit;
    if !marks || !explicit {
        // The provider places its own markers anyway.
        cache.placement = None;
    }
    let ttl = cache
        .ttl
        .take_if(|ttl| cache.placement.is_none() || !MARKER_TTLS.contains(&ttl.as_str()));
    if lost || ttl.is_some() {
        losses.add(Owner::Request, None, "cache");
    }
}

fn has_marker(request: &mut Request) -> bool {
    let mut found = false;
    request.each_marker(&mut |marker| found |= marker.is_some());
    found
}

/// Only the parts of an input message or of a tool output take a marker.
fn place_markers(request: &mut Request, losses: &mut Losses) {
    for node in &mut request.input.nodes {
        let marker = match &node.kind {
            Kind::Text(_) | Kind::Media(_) if node.role != Role::Assistant => None,
            _ => node.cache.take(),
        };
        let Some(marker) = marker else { continue };
        let parts: &mut [Node] = match &mut node.kind {
            Kind::ToolResult(result) => &mut result.output,
            _ => &mut [],
        };
        let part = parts
            .iter_mut()
            .rfind(|part| matches!(part.kind, Kind::Text(_) | Kind::Media(_)));
        match part {
            Some(part) => {
                part.cache.get_or_insert(marker);
            }
            None => losses.add(Owner::Node, None, "cache"),
        }
    }
}

/// Turns budgets and switches of another protocol into an effort, and asks for the encrypted form
/// of each thought, because the client brings the conversation back on its own.
fn translate_reasoning(request: &mut Request, upstream: &Upstream<'_>, losses: &mut Losses) {
    let caps = upstream.capabilities;
    if caps.reasoning_style == ReasoningStyle::Unsupported {
        if request.reasoning.take().is_some() {
            losses.add(Owner::Request, None, "reasoning");
        }
        return;
    }
    let config = request.reasoning.get_or_insert_default();
    config.encrypted.get_or_insert(true);
    let switched = matches!(
        config.mode,
        Some(ReasoningMode::Enabled | ReasoningMode::Adaptive)
    );
    let disabled = config.is_disabled();
    if disabled {
        config.effort =
            (caps.disabled_thinking_wire != DisabledThinkingWire::Omit).then_some(Effort::None);
    } else if config.effort.is_none() {
        let tiers = caps.effort_budgets.as_ref().unwrap_or(upstream.budgets);
        config.effort = config.budget_tokens.map(|budget| effort_for(budget, tiers));
        if switched
            && config.effort.is_none()
            && caps.has_effort_rule()
            && caps.supported_efforts.contains(&Effort::None)
        {
            config.effort = Some(Effort::Medium);
        }
    }
    if caps.has_effort_rule()
        && let Some(effort) = config.effort.take()
    {
        config.effort = Some(supported(effort, &caps.supported_efforts));
    }
    let hidden = config.returned == Some(false) || config.display.as_deref() == Some("omitted");
    let shown = config.returned == Some(true) || config.display.is_some() || switched;
    if config.summary.is_none() && shown && !hidden && !disabled {
        config.summary = Some("auto".to_owned());
    }
    // `standard` and `pro` name variants of a model, and the others only exist elsewhere.
    config.mode = None;
    config.budget_tokens = None;
    config.display = None;
    config.returned = None;
}

/// `native` tells whether a client of this protocol sent the request.
pub(super) fn write(
    request: Request,
    native: bool,
    losses: &mut Losses,
) -> Result<Value, Unsupported> {
    let Request {
        model,
        fallback,
        input,
        history,
        stream,
        // Every stream of this protocol ends with the usage.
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
        // Moved into the image tool.
        image_generation: _,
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
    if candidates.is_some_and(|count| count > 1) {
        return Err(unsupported("several choices"));
    }
    let speaks = output_modalities
        .iter()
        .any(|kind| !matches!(kind, Modality::Text | Modality::Image));
    for (present, name) in [
        (fallback.is_some(), "fallback"),
        (top_k.is_some(), "top_k"),
        (seed.is_some(), "seed"),
        (presence_penalty.is_some(), "presence_penalty"),
        (frequency_penalty.is_some(), "frequency_penalty"),
        (!stop.is_empty(), "stop"),
        (audio.is_some(), "audio"),
        (speaks, "output_modalities"),
        (session.is_some() && !native, "session"),
    ] {
        if present {
            losses.add(Owner::Request, None, name);
        }
    }

    let mut object = Map::new();
    object.put("model", model);
    let conversation = conversation::write(input, native.then_some(&layout), losses)?;
    object.put_some("instructions", conversation.instructions);
    object.put_some("input", conversation.input);
    object.put_some("max_output_tokens", max_output_tokens);
    object.put_some("stream", stream);
    object.put_some("temperature", temperature.map(Value::Number));
    object.put_some("top_p", top_p.map(Value::Number));
    object.put_some("background", background);
    object.put_some("moderation", moderation);
    object.put_some("user", user);
    object.put_some("safety_identifier", safety_identifier);
    if !metadata.is_empty() {
        object.put("metadata", metadata);
    }
    let sources = !native && super::search::controls(&tools, &extra, &mut object, losses);
    let tools = tools::write_all(tools, losses)?;
    let any = !tools.is_empty();
    if any {
        object.put("tools", tools);
    }
    // The provider rejects a choice without tools, and only its own client meant one.
    if let Some(choice) = tool_choice.filter(|_| any || native) {
        object.put("tool_choice", tools::write_choice(choice, &layout, losses));
    }
    object.put_some(
        "parallel_tool_calls",
        parallel_tool_calls.filter(|_| any || native),
    );
    let encrypted = reasoning
        .as_ref()
        .is_some_and(|reasoning| reasoning.encrypted == Some(true));
    write_reasoning(reasoning, &layout, &mut object);
    write_include(encrypted, logprobs, sources, &layout, &mut object);
    write_text(response_format, verbosity, &layout, &mut object);
    if native && let Some(session) = session {
        object.put("client_metadata", json!({"session_id": session}));
    }
    write_prompt_cache(cache, true, &mut object);
    write_service(service, &layout, &mut object, losses);
    write_history(history, &layout, &mut object);
    write_compaction(compaction, &mut object, losses);
    let mut body = layout.fill(object);
    body.extend(extra);
    Ok(Value::Object(body))
}

fn write_reasoning(reasoning: Option<ReasoningConfig>, layout: &Layout, object: &mut Object) {
    let Some(reasoning) = reasoning else { return };
    // The remaining members have no name here and were translated before. Codex says in the metadata
    // of the turn that it keeps the clock, and they stay in the layout.
    let mut config = write_reasoning_config(&reasoning);
    if let Some(layout) = layout.nested("reasoning")
        && layout.is_typed(OLD_SUMMARY)
        && let Some(summary) = config.shift_remove("summary")
    {
        config.put(OLD_SUMMARY, summary);
    }
    if !config.is_empty() || layout.nested("reasoning").is_some() {
        object.put("reasoning", config);
    }
}

fn write_include(
    encrypted: bool,
    logprobs: Option<LogprobConfig>,
    sources: bool,
    layout: &Layout,
    object: &mut Object,
) {
    let (enabled, top) = match logprobs {
        Some(LogprobConfig { enabled, top }) => (enabled == Some(true), top),
        None => (false, None),
    };
    object.put_some("top_logprobs", top);
    let wanted = [
        (ENCRYPTED, encrypted),
        (LOGPROBS, enabled),
        ("web_search_call.action.sources", sources),
    ];
    let mut names: Vec<&str> = layout
        .tokens("include")
        .filter(|name| wanted.contains(&(name, true)))
        .collect();
    for (name, wanted) in wanted {
        if wanted && !names.contains(&name) {
            names.push(name);
        }
    }
    if !names.is_empty() {
        object.put("include", names);
    }
}

fn write_text(
    format: Option<ResponseFormat>,
    verbosity: Option<String>,
    layout: &Layout,
    object: &mut Object,
) {
    let mut text = Map::new();
    let native = layout
        .nested("text")
        .is_some_and(|text| text.is_typed("format"));
    text.put_some(
        "format",
        format.map(|format| tools::write_format(format, native)),
    );
    text.put_some("verbosity", verbosity);
    if !text.is_empty() {
        object.put("text", text);
    }
}

fn write_service(service: Service, layout: &Layout, object: &mut Object, losses: &mut Losses) {
    let Service {
        tier,
        speed,
        region,
    } = service;
    write_tier(ORIGIN, tier, layout, object, losses);
    for (present, name) in [
        (speed.is_some(), "service.speed"),
        (region.is_some(), "service.region"),
    ] {
        if present {
            losses.add(Owner::Request, None, name);
        }
    }
}

fn write_history(history: ServerHistory, layout: &Layout, object: &mut Object) {
    let ServerHistory {
        previous_id,
        conversation,
        // The check of references found none of another protocol.
        cached_content: _,
        prompt,
        continuation: _,
        store,
    } = history;
    object.put_some("previous_response_id", previous_id);
    object.put_some("prompt", prompt);
    object.put_some("store", store);
    let nested = layout.nested("conversation").is_some();
    object.put_some(
        "conversation",
        conversation.map(|id| match nested {
            true => json!({"id": id}),
            false => Value::from(id),
        }),
    );
}

fn write_compaction(compaction: Option<Compact>, object: &mut Object, losses: &mut Losses) {
    match compaction {
        Some(Compact::Now { instructions }) => {
            if instructions.is_some() {
                losses.add(Owner::Request, None, "compaction.instructions");
            }
            let trigger = Value::Object(typed(TRIGGER));
            match object.get_mut("input") {
                Some(Value::Array(items)) => items.push(trigger),
                Some(input) => {
                    let message = json!({"role": "user", "content": input.take()});
                    *input = json!([message, trigger]);
                }
                None => object.put("input", vec![trigger]),
            }
        }
        Some(Compact::At { input_tokens }) => {
            let mut edit = typed("compaction");
            edit.put_some("compact_threshold", input_tokens);
            object.put("context_management", vec![Value::Object(edit)]);
        }
        Some(Compact::Window) | None => {}
    }
}
