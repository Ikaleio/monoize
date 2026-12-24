//! Token counts.
//!
//! Vendors disagree on the names of the cached counts, and on whether `completion_tokens` includes
//! the reasoning.

use super::ORIGIN;
use crate::urp::{
    BuiltinTool, Layout, MediumCounts, Native, Reader, Service, Spelling, TokenCounts, ToolUsage,
    Usage, codec::usage::count, codec::value::Object,
};
use serde_json::{Map, Value};

type Field = fn(&mut TokenCounts) -> &mut Option<u64>;

const INPUT: &str = "prompt_tokens_details";
const OUTPUT: &str = "completion_tokens_details";
const LIFETIMES: &str = "cache_creation";

fn input(counts: &mut TokenCounts) -> &mut MediumCounts {
    counts.input_by_medium.get_or_insert_default()
}

fn output(counts: &mut TokenCounts) -> &mut MediumCounts {
    counts.output_by_medium.get_or_insert_default()
}

/// The first path of a field is the one that OpenAI uses. Any other one is only written back.
const COUNTS: &[(&[&str], Field)] = &[
    (&["prompt_tokens"], |c| &mut c.input),
    (&["completion_tokens"], |c| &mut c.output),
    (&[INPUT, "cached_tokens"], |c| &mut c.cache_read),
    (&["prompt_cache_hit_tokens"], |c| &mut c.cache_read),
    (&["cached_tokens"], |c| &mut c.cache_read),
    (&[INPUT, "cache_write_tokens"], |c| &mut c.cache_write),
    (&[INPUT, "cache_creation_tokens"], |c| &mut c.cache_write),
    (&[INPUT, "cache_creation_input_tokens"], |c| {
        &mut c.cache_write
    }),
    (&[INPUT, LIFETIMES, "ephemeral_5m_input_tokens"], |c| {
        &mut c.cache_write_5m
    }),
    (&[INPUT, LIFETIMES, "ephemeral_1h_input_tokens"], |c| {
        &mut c.cache_write_1h
    }),
    (
        &[INPUT, "cache_write_tokens_details", "ttl_30m_tokens"],
        |c| &mut c.cache_write_30m,
    ),
    (
        &[INPUT, "cache_write_tokens_details", "ttl_12h_tokens"],
        |c| &mut c.cache_write_12h,
    ),
    (&[INPUT, "tool_prompt_tokens"], |c| &mut c.tool_prompt),
    (&[INPUT, "text_tokens"], |c| &mut input(c).text),
    (&[INPUT, "image_tokens"], |c| &mut input(c).image),
    (&[INPUT, "audio_tokens"], |c| &mut input(c).audio),
    (&[INPUT, "video_tokens"], |c| &mut input(c).video),
    (&[OUTPUT, "reasoning_tokens"], |c| &mut c.reasoning),
    (&[OUTPUT, "safety_tokens"], |c| &mut c.safety),
    (&[OUTPUT, "accepted_prediction_tokens"], |c| {
        &mut c.accepted_prediction
    }),
    (&[OUTPUT, "rejected_prediction_tokens"], |c| {
        &mut c.rejected_prediction
    }),
    (&[OUTPUT, "text_tokens"], |c| &mut output(c).text),
    (&[OUTPUT, "image_tokens"], |c| &mut output(c).image),
    (&[OUTPUT, "audio_tokens"], |c| &mut output(c).audio),
    (&[OUTPUT, "video_tokens"], |c| &mut output(c).video),
];

/// Calls of provider tools, by vendor.
const TOOLS: &[(&str, &str, BuiltinTool)] = &[
    ("server_tool_use", "tool_search", BuiltinTool::WebSearch),
    ("server_tool_use", "tool_fetch", BuiltinTool::WebFetch),
    (
        "server_tool_use_details",
        "web_search_requests",
        BuiltinTool::WebSearch,
    ),
    (XAI_TOOLS, "web_search_calls", BuiltinTool::WebSearch),
    (XAI_TOOLS, "x_search_calls", BuiltinTool::XSearch),
    (
        XAI_TOOLS,
        "code_interpreter_calls",
        BuiltinTool::CodeExecution,
    ),
    (XAI_TOOLS, "file_search_calls", BuiltinTool::FileSearch),
    (XAI_TOOLS, "document_search_calls", BuiltinTool::Retrieval),
    (XAI_TOOLS, "mcp_calls", BuiltinTool::Mcp),
    (
        XAI_TOOLS,
        "image_generation_calls",
        BuiltinTool::ImageGeneration,
    ),
];
const XAI_TOOLS: &str = "server_side_tool_usage_details";

pub(super) fn read(value: Value) -> Result<Usage, Value> {
    let object = match value {
        Value::Object(object) if !object.is_empty() => object,
        other => return Err(other),
    };
    let mut reader = Reader::new(object);
    let mut counts = TokenCounts::default();
    if let Some(apart) = reasoning_apart(&reader) {
        counts.output = reader.take_spelled("completion_tokens", |value| {
            count(value).map(|visible| (visible + apart, Spelling::WithoutReasoning))
        });
    }
    read_counts(&[], &mut reader, &mut counts);
    let total = counts.input.zip(counts.output);
    if let Some((input, output)) = total
        && reader.peek("total_tokens").and_then(Value::as_u64) == Some(input + output)
    {
        let _ = reader.take("total_tokens", count);
    }
    let mut tools: Vec<ToolUsage> = Vec::new();
    for group in TOOLS.chunk_by(|left, right| left.0 == right.0) {
        reader.group(group[0].0, |reader| {
            for (_, key, tool) in group {
                tools.extend(reader.take(key, count).map(|calls| ToolUsage {
                    tool: tool.clone(),
                    calls: Some(calls),
                    sessions: None,
                    minutes: None,
                    tokens: None,
                }));
            }
        });
    }
    Ok(Usage {
        counts,
        iterations: Vec::new(),
        tools,
        service: Service::default(),
        native: Some(Native::new(ORIGIN, reader.finish())),
    })
}

/// The reasoning tokens that `completion_tokens` leaves out, as the total or a comparison shows.
fn reasoning_apart(reader: &Reader) -> Option<u64> {
    let known = |value: Option<&Value>| value.and_then(Value::as_u64);
    let reasoning = known(reader.peek(OUTPUT)?.get("reasoning_tokens")).filter(|n| *n > 0)?;
    let output = known(reader.peek("completion_tokens"))?;
    let sum = known(reader.peek("prompt_tokens"))? + output + reasoning;
    (reasoning > output || known(reader.peek("total_tokens")) == Some(sum)).then_some(reasoning)
}

/// Reads the counts whose path starts with `parent`, and the objects below it.
fn read_counts(parent: &[&str], reader: &mut Reader, counts: &mut TokenCounts) {
    let depth = parent.len();
    for (path, field) in COUNTS.iter().filter(|(path, _)| path.starts_with(parent)) {
        if path.len() > depth + 1 {
            // Opening an object again finds it gone.
            reader.group(path[depth], |reader| {
                read_counts(&path[..=depth], reader, counts)
            });
            continue;
        }
        let known = reader.peek(path[depth]).cloned();
        let Some(value) = known.and_then(|value| count(value).ok()) else {
            continue;
        };
        // Two names for one count can only share a field while they agree.
        if field(counts).is_none_or(|known| known == value) {
            *field(counts) = reader.take(path[depth], count);
        }
    }
}

/// Counts that the provider always reports. Clients read them without looking whether they are there.
const ALWAYS: &[&[&str]] = &[
    &["prompt_tokens"],
    &["completion_tokens"],
    &[INPUT, "cached_tokens"],
    &[OUTPUT, "reasoning_tokens"],
];

/// Writes the counts under the names that the native object had. A zero that it did not have is left
/// out, because the client would read it as a report.
pub(super) fn write(usage: Usage) -> Object {
    let Usage {
        mut counts,
        iterations: _,
        tools,
        // The tier stands next to the usage.
        service: _,
        native,
    } = usage;
    let layout = native
        .and_then(|native| native.into_layout(ORIGIN))
        .unwrap_or_default();
    let native = !layout.is_empty();
    if !native {
        counts.input.get_or_insert(0);
        counts.output.get_or_insert(0);
    }
    let total = counts.input.zip(counts.output);
    if layout.spelling("completion_tokens") == Some(&Spelling::WithoutReasoning) {
        let reasoning = counts.reasoning.unwrap_or(0);
        counts.output = counts.output.map(|all| all.saturating_sub(reasoning));
    }
    let mut object = Map::new();
    let named = || COUNTS.iter().filter(|(path, _)| has(&layout, path));
    for (path, field) in named() {
        if let Some(value) = *field(&mut counts) {
            insert(&mut object, path, value);
        }
    }
    for (_, field) in named() {
        *field(&mut counts) = None;
    }
    for (path, field) in COUNTS {
        let value = field(&mut counts).take().unwrap_or(0);
        if value > 0 || (!native && ALWAYS.contains(path)) {
            insert(&mut object, path, value);
        }
    }
    if let Some((input, output)) = total
        && (!native || layout.is_typed("total_tokens"))
    {
        object.insert("total_tokens".to_owned(), Value::from(input + output));
    }
    for (group, key, tool) in TOOLS {
        let used = tools.iter().find(|used| used.tool == *tool);
        if let Some(calls) = used.and_then(|used| used.calls)
            && has(&layout, &[group, key])
        {
            insert(&mut object, &[group, key], calls);
        }
    }
    layout.fill(object)
}

fn has(layout: &Layout, path: &[&str]) -> bool {
    match path {
        [key] => layout.is_typed(key),
        [key, rest @ ..] => layout.nested(key).is_some_and(|inner| has(inner, rest)),
        [] => false,
    }
}

fn insert(object: &mut Object, path: &[&str], value: u64) {
    match path {
        [key] => {
            object.insert((*key).to_owned(), Value::from(value));
        }
        [key, rest @ ..] => {
            let inner = object
                .entry(*key)
                .or_insert_with(|| Value::Object(Map::new()));
            if let Value::Object(inner) = inner {
                insert(inner, rest, value);
            }
        }
        [] => {}
    }
}
