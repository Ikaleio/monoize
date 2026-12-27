//! Token counts. The wire leaves cached tokens out of `input_tokens`, and URP includes them.

use super::ORIGIN;
use crate::urp::{
    BuiltinTool, Layout, Losses, Native, Owner, Reader, Service, Slot, Spelling, Tier, TokenCounts,
    ToolUsage, Usage, UsageIteration,
    codec::usage::{self, Count, Group, count},
    codec::value::{Object, Parsed, Put, filled, is_filled, token},
};
use serde_json::{Map, Value};

const COUNTS: &[Group] = &[
    (
        "",
        &[
            ("input_tokens", |counts| &mut counts.input),
            CACHE_WRITE,
            CACHE_READ,
            ("output_tokens", |counts| &mut counts.output),
        ],
    ),
    (
        "cache_creation",
        &[
            ("ephemeral_5m_input_tokens", |counts| {
                &mut counts.cache_write_5m
            }),
            ("ephemeral_1h_input_tokens", |counts| {
                &mut counts.cache_write_1h
            }),
        ],
    ),
    (
        "output_tokens_details",
        &[
            ("thinking_tokens", |counts| &mut counts.reasoning),
            ("safety_tokens", |counts| &mut counts.safety),
        ],
    ),
];

/// Other names that relays use for a count, each after the real one.
const ALIASES: [(&str, Count); 6] = [
    (
        "prompt_tokens",
        ("input_tokens", |counts| &mut counts.input),
    ),
    (
        "completion_tokens",
        ("output_tokens", |counts| &mut counts.output),
    ),
    ("cache_read_tokens", CACHE_READ),
    ("cached_tokens", CACHE_READ),
    ("cache_creation_tokens", CACHE_WRITE),
    ("cache_write_tokens", CACHE_WRITE),
];
const CACHE_READ: Count = ("cache_read_input_tokens", |counts| &mut counts.cache_read);
const CACHE_WRITE: Count = ("cache_creation_input_tokens", |counts| {
    &mut counts.cache_write
});

const TOOLS: [(&str, BuiltinTool); 3] = [
    ("web_search_requests", BuiltinTool::WebSearch),
    ("web_fetch_requests", BuiltinTool::WebFetch),
    ("code_execution_requests", BuiltinTool::CodeExecution),
];

/// Adds up the usage objects of one stream. Each of them replaces the values that it repeats.
#[derive(Debug, Default)]
pub(super) struct Meter(Object);

impl Meter {
    /// The totals after one more object.
    pub fn add(&mut self, usage: &Value) -> Option<Usage> {
        merge(&mut self.0, usage.as_object()?);
        self.total()
    }

    pub fn total(&self) -> Option<Usage> {
        (!self.0.is_empty()).then(|| read(self.0.clone()))
    }
}

/// Adds the members of one more object. They replace the ones before, but `null` replaces nothing.
pub(super) fn merge(total: &mut Object, news: &Object) {
    for (key, value) in news {
        match (total.get_mut(key), value) {
            (_, Value::Null) => {
                total.entry(key).or_insert(Value::Null);
            }
            (Some(Value::Object(total)), Value::Object(news)) => merge(total, news),
            _ => {
                total.insert(key.clone(), value.clone());
            }
        }
    }
}

pub(super) fn complete(value: Value) -> Parsed<Usage> {
    match value {
        Value::Object(object) => Ok(read(object)),
        other => Err(other),
    }
}

fn read(object: Object) -> Usage {
    let mut reader = Reader::new(object);
    let usage = members(&mut reader);
    Usage {
        native: Some(Native::new(ORIGIN, reader.finish())),
        ..usage
    }
}

/// Takes what an object reports, which is only a part of the usage in a stream.
pub(super) fn members(reader: &mut Reader) -> Usage {
    let counts = inclusive(read_counts(reader));
    let iterations = reader.list("iterations", |run| {
        iteration(run).map(|run| (run, Slot::Typed(Spelling::Plain)))
    });
    let tools = reader.group("server_tool_use", |tools| {
        let calls = |(key, tool)| {
            tools.take(key, count).map(|calls| ToolUsage {
                tool,
                calls: Some(calls),
                sessions: None,
                minutes: None,
                tokens: None,
            })
        };
        TOOLS.into_iter().filter_map(calls).collect()
    });
    Usage {
        counts,
        iterations: iterations.unwrap_or_default(),
        tools: tools.unwrap_or_default(),
        service: Service {
            tier: reader.take_spelled("service_tier", |value| {
                token(value).map(|(name, spelling)| (Tier::read(ORIGIN, &name), spelling))
            }),
            speed: reader.take("speed", filled),
            region: reader.take("inference_geo", filled),
        },
        native: None,
    }
}

/// Reads one model run, which counts like the whole object.
fn iteration(value: Value) -> Parsed<UsageIteration> {
    let mut reader = match value {
        Value::Object(object) if is_filled(object.get("type")) => Reader::new(object),
        other => return Err(other),
    };
    Ok(UsageIteration {
        name: reader.take("type", filled).unwrap_or_default(),
        model: reader.take("model", filled),
        counts: inclusive(read_counts(&mut reader)),
        native: Some(Native::new(ORIGIN, reader.finish())),
    })
}

fn read_counts(reader: &mut Reader) -> TokenCounts {
    let mut counts = usage::read(COUNTS, reader);
    for (alias, (_, field)) in ALIASES {
        if field(&mut counts).is_none() {
            *field(&mut counts) = reader.take(alias, count);
        }
    }
    counts
}

fn inclusive(mut counts: TokenCounts) -> TokenCounts {
    let sum = |parts: &[Option<u64>]| parts.iter().copied().flatten().reduce(|a, b| a + b);
    counts.cache_write = counts
        .cache_write
        .or(sum(&[counts.cache_write_5m, counts.cache_write_1h]));
    counts.input = sum(&[counts.input, counts.cache_read, counts.cache_write]);
    counts
}

/// Writes the usage of a complete response.
pub(super) fn write(mut usage: Usage, losses: &mut Losses) -> Object {
    let layout = usage
        .native
        .take()
        .and_then(|native| native.into_layout(ORIGIN))
        .unwrap_or_default();
    layout.clone().fill(write_members(usage, &layout, losses))
}

/// Writes the members of a usage object, except for the ones that only its layout has.
pub(super) fn write_members(usage: Usage, layout: &Layout, losses: &mut Losses) -> Object {
    let Usage {
        counts,
        iterations,
        tools,
        service,
        native: _,
    } = usage;
    let mut object = write_counts(counts, layout);
    if layout.is_empty() {
        // Clients of this protocol add these two up without a look whether they are there.
        for required in ["input_tokens", "output_tokens"] {
            object.entry(required).or_insert_with(|| 0.into());
        }
    }
    if !iterations.is_empty() {
        let runs = iterations.into_iter().map(write_iteration);
        object.put("iterations", runs.collect::<Vec<_>>());
    }
    let mut requests = Map::new();
    for usage in tools {
        let ToolUsage {
            tool,
            calls,
            sessions,
            minutes,
            tokens,
        } = usage;
        match TOOLS.iter().find(|(_, known)| *known == tool) {
            Some((key, _)) => requests.put_some(key, calls),
            None => losses.add(Owner::Message, None, "usage.tools"),
        }
        if sessions.is_some() || minutes.is_some() || tokens.is_some() {
            losses.add(Owner::Message, None, "usage.tools");
        }
    }
    if !requests.is_empty() {
        object.put("server_tool_use", requests);
    }
    let Service {
        tier,
        speed,
        region,
    } = service;
    if let Some(tier) = tier {
        let token = layout.token("service_tier", |name| Tier::read(ORIGIN, name) == tier);
        match token.or_else(|| tier.reported(ORIGIN)) {
            Some(name) => object.put("service_tier", name),
            None => losses.add(Owner::Message, None, "service.tier"),
        }
    }
    object.put_some("speed", speed);
    object.put_some("inference_geo", region);
    object
}

fn write_counts(mut counts: TokenCounts, layout: &Layout) -> Object {
    let cached = counts.cache_read.unwrap_or(0) + counts.cache_write.unwrap_or(0);
    counts.input = counts.input.map(|input| input.saturating_sub(cached));
    let mut object = usage::write(COUNTS, &counts, layout);
    for (alias, (name, field)) in ALIASES {
        if layout.is_typed(alias) {
            object.shift_remove(name);
            object.put_some(alias, *field(&mut counts));
        }
    }
    object
}

fn write_iteration(run: UsageIteration) -> Value {
    let UsageIteration {
        name,
        model,
        counts,
        native,
    } = run;
    let layout = native
        .and_then(|native| native.into_layout(ORIGIN))
        .unwrap_or_default();
    let mut object = write_counts(counts, &layout);
    object.put("type", name);
    object.put_some("model", model);
    Value::Object(layout.fill(object))
}
