//! Writes a request.

use super::request::COMPACT_EDIT;
use super::write::unsupported;
use super::{ORIGIN, conversation, tools};
use crate::urp::{
    CacheBreakpoint, CachePlacement, Compact, Effort, Fallback, Layout, Losses, Modality, Owner,
    PromptCache, ReasoningConfig, ReasoningMode, Request, ResponseFormat, ServerHistory, Service,
    Tier, Unsupported,
    capabilities::{DisabledThinkingWire, ReasoningStyle, ResolvedModelCapabilities},
    codec::effort::{budget_of, effort_for},
    codec::schema::json_schema,
    codec::value::{Object, Put},
    codec::{Upstream, adapt, write_cache_control},
};
use serde_json::{Map, Value, json};

/// How many markers one request may hold.
const MARKER_LIMIT: usize = 4;
const MARKER_TTLS: [&str; 2] = ["5m", "1h"];
/// The smallest thinking budget that the provider accepts.
const MINIMAL_BUDGET: u64 = 1024;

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
        let explicit = upstream.capabilities.supports_explicit_cache_breakpoints;
        adapt::translate_markers(&mut request, explicit.then_some(&MARKER_TTLS), losses);
        request.input.nodes = adapt::join_reasoning(std::mem::take(&mut request.input.nodes));
        adapt::assign_call_ids(&mut request.input.nodes, is_call_id);
        if let Some(what) = request.history.reference() {
            return Err(unsupported(what));
        }
    }
    adapt::limit_markers(&mut request, MARKER_LIMIT);
    if request.candidates.is_some_and(|count| count > 1) {
        return Err(unsupported("several choices"));
    }
    if request
        .output_modalities
        .iter()
        .any(|kind| *kind != Modality::Text)
        || request.image_generation.is_some()
    {
        losses.add(Owner::Request, None, "output_modalities");
    }
    write(request, upstream, native, losses)
}

fn is_call_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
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
        stream_usage: _,
        candidates: _,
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
        output_modalities: _,
        image_generation: _,
        audio,
        tools,
        tool_choice,
        parallel_tool_calls,
        cache,
        service,
        compaction,
        context_edits,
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
    for (present, name) in [
        (seed.is_some(), "seed"),
        (presence_penalty.is_some(), "presence_penalty"),
        (frequency_penalty.is_some(), "frequency_penalty"),
        (logprobs.is_some(), "logprobs"),
        (verbosity.is_some(), "verbosity"),
        (audio.is_some(), "audio"),
        (background.is_some(), "background"),
        (moderation.is_some(), "moderation"),
        (session.is_some(), "session"),
        (safety_identifier.is_some(), "safety_identifier"),
        (!metadata.is_empty(), "metadata"),
    ] {
        if present {
            losses.add(Owner::Request, None, name);
        }
    }

    let mut object = Map::new();
    object.put("model", model);
    let conversation = conversation::write(input, layout.spelling("system"), losses)?;
    object.put_some("system", conversation.system);
    object.put("messages", conversation.messages);
    let limit = upstream.capabilities.default_max_tokens.filter(|_| !native);
    object.put_some("max_tokens", max_output_tokens.or(limit));
    object.put_some("stream", stream);
    object.put_some("temperature", temperature.map(Value::Number));
    object.put_some("top_p", top_p.map(Value::Number));
    object.put_some("top_k", top_k.map(Value::Number));
    if !stop.is_empty() {
        object.put("stop_sequences", stop);
    }
    let selection = tools::Selection {
        tools,
        choice: tool_choice,
        parallel: parallel_tool_calls,
    };
    tools::write_all(selection, &layout, &mut object, losses)?;
    let mut output = Map::new();
    if let Some(reasoning) = reasoning {
        if reasoning.persistent.is_some() {
            return Err(unsupported("persistent reasoning"));
        }
        if native {
            write_own_reasoning(reasoning, &layout, &mut object, &mut output, losses);
        } else {
            let summarizing = matches!(compaction, Some(Compact::Now { .. } | Compact::Window));
            write_reasoning(
                reasoning,
                upstream,
                &mut object,
                &mut output,
                losses,
                summarizing,
            )?;
        }
    }
    write_response_format(response_format, &mut output, losses);
    if !output.is_empty() {
        object.put("output_config", output);
    }
    object.put_some("metadata", user.map(|user| json!({"user_id": user})));
    write_cache(cache, native, &mut object, losses);
    write_service(service, &layout, &mut object, losses);
    write_history(history, &layout, &mut object, losses);
    write_fallback(fallback, &mut object);
    write_compaction(compaction, &mut object);
    super::context::write(context_edits, &layout, &mut object);
    let mut body = layout.fill(object);
    body.extend(extra);
    Ok(Value::Object(body))
}

/// The thinking switch of a client of this protocol goes out as it came.
fn write_own_reasoning(
    reasoning: ReasoningConfig,
    layout: &Layout,
    object: &mut Object,
    output: &mut Object,
    losses: &mut Losses,
) {
    let ReasoningConfig {
        effort,
        mode,
        budget_tokens,
        summary,
        display,
        returned,
        encrypted,
        context,
        persistent: _,
    } = reasoning;
    // A transform can set what the protocol has no member for.
    for (present, name) in [
        (summary.is_some(), "reasoning.summary"),
        (returned.is_some(), "reasoning.returned"),
        (encrypted.is_some(), "reasoning.encrypted"),
        (context.is_some(), "reasoning.context"),
    ] {
        if present {
            losses.add(Owner::Request, None, name);
        }
    }
    let mut thinking = Map::new();
    thinking.put_some("type", mode.as_ref().map(ReasoningMode::as_str));
    thinking.put_some("budget_tokens", budget_tokens);
    thinking.put_some("display", display);
    if !thinking.is_empty() || layout.is_typed("thinking") {
        object.put("thinking", thinking);
    }
    output.put_some("effort", effort.as_ref().map(Effort::as_str));
}

/// For a client of another protocol, the switch follows from the effort or the budget and from what
/// the model accepts.
fn write_reasoning(
    reasoning: ReasoningConfig,
    upstream: &Upstream<'_>,
    object: &mut Object,
    output: &mut Object,
    losses: &mut Losses,
    summarizing: bool,
) -> Result<(), Unsupported> {
    let caps = upstream.capabilities;
    let adaptive = caps.reasoning_style == ReasoningStyle::AdaptiveEffort;
    let shown = display_of(&reasoning);
    let mode = thinking_mode(&reasoning, shown == Some("summarized"), caps);
    let ReasoningConfig {
        effort,
        // `thinking_mode` and `display_of` read these.
        mode: _,
        summary: _,
        returned: _,
        budget_tokens,
        display,
        // Every thought of this protocol comes with its state.
        encrypted: _,
        context,
        persistent: _,
    } = reasoning;
    if context.is_some() {
        losses.add(Owner::Request, None, "reasoning.context");
    }
    let Some(mode) = mode else {
        if effort.is_some_and(|effort| effort != Effort::None) || budget_tokens.is_some() {
            losses.add(Owner::Request, None, "reasoning");
        }
        return Ok(());
    };
    let tiers = caps.effort_budgets.as_ref().unwrap_or(upstream.budgets);
    let mut thinking = Map::new();
    thinking.put("type", mode.as_str());
    if mode == ReasoningMode::Enabled {
        let of_effort = |effort| budget_of(effort, tiers);
        let budget = budget_tokens.or_else(|| of_effort(effort.as_ref()?));
        let budget = budget.unwrap_or(tiers.medium);
        // The thoughts are a part of the output.
        let limit = object.get("max_tokens").and_then(Value::as_u64);
        let budget = limit.map_or(budget, |limit| budget.min(limit.saturating_sub(1)));
        thinking.put("budget_tokens", budget.max(MINIMAL_BUDGET));
    }
    let switched_on = matches!(mode, ReasoningMode::Enabled | ReasoningMode::Adaptive);
    let shown = shown.filter(|_| switched_on && adaptive);
    thinking.put_some("display", display.or(shown.map(str::to_owned)));
    if switched_on {
        check_thinking(&mode, caps, object, summarizing)?;
    }
    if mode == ReasoningMode::Adaptive {
        let effort = effort.or_else(|| Some(effort_for(budget_tokens?, tiers)));
        let extra_high = caps.supported_efforts.iter().any(|e| e.as_str() == "xhigh");
        let effort = match effort {
            Some(Effort::Minimal) if budget_tokens.is_some() => Some(Effort::Low),
            // The next level up would cost more than the client asked for.
            Some(Effort::XHigh) if !extra_high => Some(Effort::High),
            Some(Effort::None | Effort::Minimal) => None,
            effort => effort,
        };
        output.put_some("effort", effort.as_ref().map(Effort::as_str));
    }
    object.put("thinking", thinking);
    Ok(())
}

/// Refuses what the provider rejects together with thinking.
fn check_thinking(
    mode: &ReasoningMode,
    caps: &ResolvedModelCapabilities,
    object: &Object,
    summarizing: bool,
) -> Result<(), Unsupported> {
    let forced = object
        .get("tool_choice")
        .is_some_and(|choice| choice["type"] == "any" || choice["type"] == "tool");
    if forced && (*mode == ReasoningMode::Enabled || caps.rejects_forced_tool_choice_with_adaptive)
    {
        return Err(unsupported("a forced tool call together with thinking"));
    }
    let last = object
        .get("messages")
        .and_then(Value::as_array)
        .and_then(|messages| messages.last());
    // The last assistant turn is history, not a prefill, when asking for a summary.
    if !summarizing && last.is_some_and(|message| message["role"] == "assistant") {
        return Err(unsupported("the start of an answer together with thinking"));
    }
    Ok(())
}

/// Whether the client wants to see the thoughts. Newer models hide them unless told otherwise.
fn display_of(reasoning: &ReasoningConfig) -> Option<&'static str> {
    let summary = reasoning.summary.as_deref();
    let shown = reasoning
        .returned
        .or(summary.map(|summary| summary != "none"))?;
    Some(if shown { "summarized" } else { "omitted" })
}

/// `None` leaves the choice to the provider.
fn thinking_mode(
    reasoning: &ReasoningConfig,
    summarized: bool,
    caps: &ResolvedModelCapabilities,
) -> Option<ReasoningMode> {
    if reasoning.is_disabled() {
        return match caps.disabled_thinking_wire {
            DisabledThinkingWire::Disabled => Some(ReasoningMode::Disabled),
            DisabledThinkingWire::BetweenTools => Some(ReasoningMode::BetweenTools),
            DisabledThinkingWire::Omit => None,
        };
    }
    let adaptive = caps.reasoning_style == ReasoningStyle::AdaptiveEffort;
    match &reasoning.mode {
        // These name variants of a Responses model.
        None | Some(ReasoningMode::Standard | ReasoningMode::Pro) => {}
        Some(mode) => return Some(mode.clone()),
    }
    if reasoning.effort.is_none() && reasoning.budget_tokens.is_none() {
        // Only a thinking object can ask to see the thoughts.
        return (adaptive && summarized).then_some(ReasoningMode::Adaptive);
    }
    match caps.reasoning_style {
        ReasoningStyle::AdaptiveEffort => Some(ReasoningMode::Adaptive),
        ReasoningStyle::Budget => Some(ReasoningMode::Enabled),
        ReasoningStyle::Unsupported | ReasoningStyle::Effort => None,
    }
}

fn write_response_format(format: Option<ResponseFormat>, output: &mut Object, losses: &mut Losses) {
    match format {
        Some(ResponseFormat::JsonSchema { schema, .. }) => output.put(
            "format",
            json!({"type": "json_schema", "schema": json_schema(schema)}),
        ),
        Some(ResponseFormat::JsonObject) => losses.add(Owner::Request, None, "response_format"),
        Some(ResponseFormat::Text) | None => {}
    }
}

fn write_cache(cache: PromptCache, native: bool, object: &mut Object, losses: &mut Losses) {
    let PromptCache {
        placement,
        ttl,
        key,
        retention,
        managed,
    } = cache;
    if key.is_some() || retention.is_some() {
        losses.add(Owner::Request, None, "cache");
    }
    // The implicit mode of another protocol needs no request, because it is the default there.
    if placement == Some(CachePlacement::Implicit) && (native || managed) {
        let ttl = ttl.filter(|ttl| native || MARKER_TTLS.contains(&ttl.as_str()));
        let marker = CacheBreakpoint {
            ttl,
            managed: false,
        };
        object.put("cache_control", write_cache_control(&marker));
    }
}

fn write_service(service: Service, layout: &Layout, object: &mut Object, losses: &mut Losses) {
    let Service {
        tier,
        speed,
        region,
    } = service;
    if let Some(tier) = tier {
        let token = layout.token("service_tier", |name| Tier::read(ORIGIN, name) == tier);
        match token.or_else(|| tier.requested(ORIGIN)) {
            Some(name) => object.put("service_tier", name),
            None => losses.add(Owner::Request, None, "service.tier"),
        }
    }
    object.put_some("speed", speed);
    object.put_some("inference_geo", region);
}

fn write_history(
    history: ServerHistory,
    layout: &Layout,
    object: &mut Object,
    losses: &mut Losses,
) {
    let ServerHistory {
        previous_id,
        conversation: _,
        cached_content: _,
        prompt: _,
        continuation: _,
        store,
    } = history;
    match (previous_id, store) {
        (Some(id), _) => object.put(
            "thread",
            json!({"type": "continue", "previous_message_id": id}),
        ),
        (None, Some(true)) if layout.is_typed("thread") => {
            object.put("thread", json!({"type": "create"}))
        }
        (None, Some(true)) => losses.add(Owner::Request, None, "history.store"),
        (None, _) => {}
    }
}

fn write_fallback(fallback: Option<Fallback>, object: &mut Object) {
    match fallback {
        Some(Fallback::Provider) => object.put("fallbacks", "default"),
        Some(Fallback::Models(models)) => {
            let entries = models.into_iter().map(|entry| {
                let mut typed = Map::new();
                typed.put("model", entry.model);
                let layout = entry.native.and_then(|native| native.into_layout(ORIGIN));
                Value::Object(layout.unwrap_or_default().fill(typed))
            });
            object.put("fallbacks", entries.collect::<Vec<_>>());
        }
        None => {}
    }
}

fn write_compaction(compaction: Option<Compact>, object: &mut Object) {
    match compaction {
        Some(Compact::Window) => object.put("compaction", json!({"type":"summarize"})),
        Some(Compact::Now { instructions }) => {
            let mut request = Map::new();
            request.put("type", "summarize");
            request.put_some("instructions", instructions);
            object.put("compaction", request);
        }
        Some(Compact::At { input_tokens }) => {
            let mut edit = Map::new();
            edit.put("type", COMPACT_EDIT);
            let trigger = input_tokens.map(|n| json!({"type": "input_tokens", "value": n}));
            edit.put_some("trigger", trigger);
            object.put("context_management", json!({"edits": [edit]}));
        }
        None => {}
    }
}
