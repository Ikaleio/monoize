//! Reasoning controls, which every vendor spells in its own way.

use super::request::OPTIONS;
use super::unsupported;
use crate::urp::{
    ChatDialect, Effort, Layout, Losses, Owner, Reader, ReasoningConfig, ReasoningMode,
    Unsupported,
    codec::Upstream,
    codec::effort::effort_for,
    codec::value::{Object, Parsed, Put, boolean, filled, unsigned},
};
use serde_json::{Map, Value, json};

/// A member at the top of the request, or inside of an object there.
type Place = (&'static str, &'static str);

const EFFORT: &[Place] = &[("reasoning", "effort"), ("", "reasoning_effort")];
const MODE: &[Place] = &[
    ("thinking", "type"),
    ("reasoning", "mode"),
    ("reasoning", "enabled"),
    ("", "enable_thinking"),
    ("chat_template_kwargs", "enable_thinking"),
];
const BUDGET: &[Place] = &[
    ("thinking", "budget_tokens"),
    ("reasoning", "max_tokens"),
    ("", "thinking_budget"),
];
const SUMMARY: &[Place] = &[("reasoning", "summary")];
const CONTEXT: &[Place] = &[("reasoning", "context")];
const DISPLAY: &[Place] = &[("thinking", "display"), ("", "thinking_display")];
const RETURNED: &[Place] = &[("reasoning", "exclude"), ("", "include_reasoning")];

/// Members at the top of the request, with the dialects that know them. Every dialect knows
/// `reasoning_effort`.
const KNOWN: &[(&str, &[ChatDialect])] = {
    use ChatDialect::{DeepSeek, Generic, OpenRouter, Vercel};
    &[
        ("reasoning", &[Generic, OpenRouter, Vercel]),
        ("include_reasoning", &[Generic, OpenRouter]),
        ("thinking", &[Generic, DeepSeek]),
        ("thinking_display", &[Generic]),
        ("thinking_budget", &[Generic]),
        ("enable_thinking", &[Generic]),
        ("chat_template_kwargs", &[Generic]),
    ]
};

fn switch(value: Value) -> Parsed<ReasoningMode> {
    boolean(value).map(|on| match on {
        true => ReasoningMode::Enabled,
        false => ReasoningMode::Disabled,
    })
}

/// Takes a member for a field that no earlier member filled. A second one stays in the layout.
fn fill<T>(
    field: &mut Option<T>,
    reader: &mut Reader,
    key: &str,
    parse: impl FnOnce(Value) -> Parsed<T>,
) {
    if field.is_none() {
        *field = reader.take(key, parse);
    }
}

pub(super) fn read(reader: &mut Reader) -> Option<ReasoningConfig> {
    let mut config = ReasoningConfig::default();
    let thinking = reader.object("thinking", |thinking| {
        config.mode = thinking.take("type", filled).map(ReasoningMode::from);
        config.budget_tokens = thinking.take("budget_tokens", unsigned);
        config.display = thinking.take("display", filled);
    });
    let reasoning = reader.object("reasoning", |reasoning| {
        read_object(reasoning, &mut config);
    });
    fill(&mut config.effort, reader, "reasoning_effort", |value| {
        filled(value).map(Effort::from)
    });
    fill(&mut config.mode, reader, "enable_thinking", switch);
    reader.group("chat_template_kwargs", |template| {
        fill(&mut config.mode, template, "enable_thinking", switch);
    });
    fill(
        &mut config.budget_tokens,
        reader,
        "thinking_budget",
        unsigned,
    );
    fill(&mut config.display, reader, "thinking_display", filled);
    fill(&mut config.returned, reader, "include_reasoning", boolean);
    let asked = thinking.is_some() || reasoning.is_some() || config != ReasoningConfig::default();
    asked.then_some(config)
}

/// Reads a `reasoning` object.
pub(super) fn read_reasoning(reader: &mut Reader) -> ReasoningConfig {
    let mut config = ReasoningConfig::default();
    read_object(reader, &mut config);
    config
}

fn read_object(reader: &mut Reader, config: &mut ReasoningConfig) {
    config.effort = reader.take("effort", filled).map(Effort::from);
    config.summary = reader.take("summary", filled);
    config.context = reader.take("context", filled);
    config.returned = reader.take("exclude", boolean).map(|exclude| !exclude);
    fill(&mut config.budget_tokens, reader, "max_tokens", unsigned);
    fill(&mut config.mode, reader, "mode", |value| {
        filled(value).map(ReasoningMode::from)
    });
    fill(&mut config.mode, reader, "enabled", switch);
}

/// Writes the controls the way the client did, unless the upstream does not know its members.
pub(super) fn write(
    config: ReasoningConfig,
    layout: &Layout,
    upstream: &Upstream<'_>,
    object: &mut Object,
    losses: &mut Losses,
) -> Result<(), Unsupported> {
    if !layout.is_empty() && fits(layout, upstream.dialect) {
        write_back(config, layout, object);
        return Ok(());
    }
    translate(config, upstream, object, losses)
}

/// Whether the upstream knows every member that the client used.
fn fits(layout: &Layout, dialect: ChatDialect) -> bool {
    KNOWN
        .iter()
        .all(|(member, dialects)| !layout.is_typed(member) || dialects.contains(&dialect))
}

/// Writes the controls into the members that the client used.
pub(super) fn write_back(config: ReasoningConfig, layout: &Layout, object: &mut Object) {
    for member in ["thinking", "reasoning"] {
        if layout.is_typed(member) {
            object.put(member, Map::new());
        }
    }
    let ReasoningConfig {
        effort,
        mode,
        budget_tokens,
        summary,
        display,
        returned,
        // Chat has neither.
        encrypted: _,
        persistent: _,
        context,
    } = config;
    let text = |value: Option<String>| value.map(Value::from);
    let mode = mode.map(|mode| match place(layout, MODE).1 {
        "type" | "mode" => Value::from(mode.as_str()),
        _ => Value::from(mode != ReasoningMode::Disabled),
    });
    let returned = returned.map(|returned| match place(layout, RETURNED).1 {
        "exclude" => Value::from(!returned),
        _ => Value::from(returned),
    });
    for (places, value) in [
        (EFFORT, effort.map(|effort| Value::from(effort.as_str()))),
        (MODE, mode),
        (BUDGET, budget_tokens.map(Value::from)),
        (SUMMARY, text(summary)),
        (CONTEXT, text(context)),
        (DISPLAY, text(display)),
        (RETURNED, returned),
    ] {
        if let Some(value) = value {
            put(object, place(layout, places), value);
        }
    }
}

/// Where the client had the value, or else the first member that it could have used.
fn place(layout: &Layout, places: &[Place]) -> Place {
    let used = |(parent, key): &Place| match *parent {
        "" => layout.is_typed(key),
        parent => layout.nested(parent).is_some_and(|l| l.is_typed(key)),
    };
    let open = |(parent, _): &Place| layout.is_typed(parent);
    let last = places.len() - 1;
    let found = places.iter().find(|place| used(place));
    *found
        .or_else(|| places.iter().find(|place| open(place)))
        .unwrap_or(&places[last])
}

fn put(object: &mut Object, (parent, key): Place, value: Value) {
    if parent.is_empty() {
        object.put(key, value);
        return;
    }
    let inner = object
        .entry(parent)
        .or_insert_with(|| Value::Object(Map::new()));
    if let Value::Object(inner) = inner {
        inner.put(key, value);
    }
}

/// Writes the controls of a request that spells them in another way than the upstream.
fn translate(
    config: ReasoningConfig,
    upstream: &Upstream<'_>,
    object: &mut Object,
    losses: &mut Losses,
) -> Result<(), Unsupported> {
    let disabled = config.is_disabled();
    let hidden = is_hidden(&config);
    let ReasoningConfig {
        effort,
        mode,
        budget_tokens,
        summary,
        display,
        returned: _,
        encrypted: _,
        context,
        persistent,
    } = config;
    if persistent.is_some() {
        return Err(unsupported("persistent reasoning"));
    }
    let mut lose = |present: bool, path: &str| {
        if present {
            losses.add(Owner::Request, None, path);
        }
    };
    lose(context.is_some(), "reasoning.context");
    let dialect = upstream.dialect;
    let effort = if disabled { Some(Effort::None) } else { effort };
    let aggregator = matches!(dialect, ChatDialect::OpenRouter | ChatDialect::Vercel);
    if !aggregator {
        lose(summary.is_some(), "reasoning.summary");
        lose(display.is_some(), "reasoning.display");
        let budgets = upstream.capabilities.effort_budgets.as_ref();
        let budgets = budgets.unwrap_or(upstream.budgets);
        let effort = effort.or_else(|| budget_tokens.map(|budget| effort_for(budget, budgets)));
        let switched = effort.is_some() || mode.is_some();
        if dialect == ChatDialect::DeepSeek && switched {
            let kind = if disabled { "disabled" } else { "enabled" };
            object.put("thinking", json!({"type": kind}));
        }
        if !(disabled && dialect == ChatDialect::DeepSeek) {
            object.put_some("reasoning_effort", effort.as_ref().map(Effort::as_str));
        }
        return Ok(());
    }
    let mut reasoning = Map::new();
    let level = effort.as_ref().map(Effort::as_str);
    match (level, budget_tokens) {
        (Some(level), _) => reasoning.put("effort", level),
        (None, Some(budget)) => reasoning.put("max_tokens", budget),
        (None, None) if mode.is_some() => reasoning.put("enabled", true),
        (None, None) => {}
    }
    if dialect == ChatDialect::OpenRouter {
        reasoning.put_some("summary", summary.filter(|summary| summary != "none"));
    } else {
        lose(summary.is_some(), "reasoning.summary");
    }
    if hidden && !disabled {
        reasoning.put("exclude", true);
    }
    // Only this member of the gateway carries how Claude shows its thinking.
    if dialect == ChatDialect::Vercel
        && mode == Some(ReasoningMode::Adaptive)
        && let Some(display) = display
    {
        let mut options = Map::new();
        options.put("thinking", json!({"type": "adaptive", "display": display}));
        options.put_some("effort", level);
        object.put(OPTIONS, json!({"anthropic": options}));
    }
    object.put("reasoning", reasoning);
    Ok(())
}

/// Whether the client does not want to see the reasoning. Aggregators show it by default, and every
/// other protocol only on request.
fn is_hidden(config: &ReasoningConfig) -> bool {
    match (config.returned, &config.display, &config.summary) {
        (Some(returned), _, _) => !returned,
        (None, Some(display), _) => display == "omitted",
        (None, None, Some(summary)) => summary == "none",
        (None, None, None) => true,
    }
}

/// Whether a request asks for words of the reasoning.
pub(super) fn wants_words(config: &ReasoningConfig) -> bool {
    match &config.summary {
        Some(summary) => summary != "none",
        None => {
            !config.is_disabled()
                && (config.effort.is_some() || config.budget_tokens.is_some())
                && config.display.as_deref() != Some("omitted")
        }
    }
}
