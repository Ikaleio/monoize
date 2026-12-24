//! Token counts and the calls of provider tools.

use super::ORIGIN;
use crate::urp::{
    BuiltinTool, Layout, Losses, MediumCounts, Native, Owner, Reader, Service, Slot, Spelling,
    Tier, TokenCounts, ToolUsage, Usage,
    codec::openai::tier,
    codec::usage::{self, Count, Group, count},
    codec::value::{Object, Put},
};
use serde_json::{Map, Value};

const INPUT_DETAILS: &str = "input_tokens_details";
const OUTPUT_DETAILS: &str = "output_tokens_details";
/// The second name is that of Chat Completions, as in [`ALIASES`].
const INPUT_NAMES: [&str; 2] = [INPUT_DETAILS, "prompt_tokens_details"];
const OUTPUT_NAMES: [&str; 2] = [OUTPUT_DETAILS, "completion_tokens_details"];

const TOTALS: &[Group] = &[(
    "",
    &[
        ("input_tokens", |counts| &mut counts.input),
        ("output_tokens", |counts| &mut counts.output),
    ],
)];

const INPUT: &[Group] = &[
    (
        "",
        &[
            ("cached_tokens", |counts| &mut counts.cache_read),
            CACHE_WRITE,
            ("tool_prompt_tokens", |counts| &mut counts.tool_prompt),
            ("text_tokens", |counts| &mut input(counts).text),
            ("image_tokens", |counts| &mut input(counts).image),
            ("audio_tokens", |counts| &mut input(counts).audio),
        ],
    ),
    (
        "cache_write_tokens_details",
        &[
            ("ttl_30m_tokens", |counts| &mut counts.cache_write_30m),
            ("ttl_12h_tokens", |counts| &mut counts.cache_write_12h),
        ],
    ),
];
const CACHE_WRITE: Count = ("cache_write_tokens", |counts| &mut counts.cache_write);

const OUTPUT: &[Group] = &[(
    "",
    &[
        ("reasoning_tokens", |counts| &mut counts.reasoning),
        ("safety_tokens", |counts| &mut counts.safety),
        ("accepted_prediction_tokens", |counts| {
            &mut counts.accepted_prediction
        }),
        ("rejected_prediction_tokens", |counts| {
            &mut counts.rejected_prediction
        }),
        ("text_tokens", |counts| &mut output(counts).text),
        ("image_tokens", |counts| &mut output(counts).image),
        ("audio_tokens", |counts| &mut output(counts).audio),
    ],
)];

/// Names of Chat Completions, which some relays send here too.
const ALIASES: [(&str, Count); 3] = [
    (
        "prompt_tokens",
        ("input_tokens", |counts| &mut counts.input),
    ),
    (
        "completion_tokens",
        ("output_tokens", |counts| &mut counts.output),
    ),
    ("cache_creation_tokens", CACHE_WRITE),
];

/// The run of the image model, next to `usage`.
const IMAGE_RUN: &[Group] = &[
    (
        "",
        &[
            ("input_tokens", |counts| &mut counts.input),
            ("output_tokens", |counts| &mut counts.output),
            ("cached_tokens", |counts| &mut counts.cache_read),
        ],
    ),
    (
        "input_tokens_details",
        &[
            ("text_tokens", |counts| &mut input(counts).text),
            ("image_tokens", |counts| &mut input(counts).image),
        ],
    ),
    (
        "cached_tokens_details",
        &[
            ("cached_text_tokens", |counts| &mut cached(counts).text),
            ("cached_image_tokens", |counts| &mut cached(counts).image),
        ],
    ),
    (
        "output_tokens_details",
        &[
            ("text_tokens", |counts| &mut output(counts).text),
            ("image_tokens", |counts| &mut output(counts).image),
        ],
    ),
];

/// Where vendors count the calls of their tools, inside of `usage`.
const CALLS: &[(&str, &[(&str, BuiltinTool)])] = &[
    (
        "server_side_tool_usage_details",
        &[
            ("web_search_calls", BuiltinTool::WebSearch),
            ("x_search_calls", BuiltinTool::XSearch),
            ("code_interpreter_calls", BuiltinTool::CodeExecution),
            ("file_search_calls", BuiltinTool::FileSearch),
            ("document_search_calls", BuiltinTool::Retrieval),
            ("mcp_calls", BuiltinTool::Mcp),
            ("image_generation_calls", BuiltinTool::ImageGeneration),
        ],
    ),
    (
        "server_tool_use_details",
        &[("web_search_requests", BuiltinTool::WebSearch)],
    ),
    (
        "server_tool_use",
        &[
            ("tool_search", BuiltinTool::WebSearch),
            ("tool_fetch", BuiltinTool::WebFetch),
        ],
    ),
];

const TOOLS: &str = "tool_usage";
const IMAGES: &str = "image_gen";
const SEARCHES: &str = "web_search";
const SEARCH_CALLS: &str = "num_requests";

fn input(counts: &mut TokenCounts) -> &mut MediumCounts {
    counts.input_by_medium.get_or_insert_default()
}

fn cached(counts: &mut TokenCounts) -> &mut MediumCounts {
    counts.cache_read_by_medium.get_or_insert_default()
}

fn output(counts: &mut TokenCounts) -> &mut MediumCounts {
    counts.output_by_medium.get_or_insert_default()
}

/// Reads what a response object says about its cost.
pub(super) fn read(response: &mut Reader) -> Option<Usage> {
    let usage = response.take_slot("usage", |value| match value {
        Value::Object(object) => Ok((read_object(object), Slot::Typed(Spelling::Plain))),
        other => Err(other),
    });
    let mut tools = Vec::new();
    response.group(TOOLS, |reader| {
        reader.group(SEARCHES, |searches| {
            take_calls(searches, SEARCH_CALLS, &BuiltinTool::WebSearch, &mut tools)
        });
        let tokens = reader.group(IMAGES, |images| {
            let counts = usage::read(IMAGE_RUN, images);
            take_total(images, &counts);
            Box::new(counts)
        });
        if tokens.is_some() {
            entry(&mut tools, &BuiltinTool::ImageGeneration).tokens = tokens;
        }
    });
    if usage.is_none() && tools.is_empty() {
        return None;
    }
    let mut usage = usage.unwrap_or_default();
    for more in tools {
        let held = entry(&mut usage.tools, &more.tool);
        held.calls = held.calls.or(more.calls);
        held.tokens = more.tokens;
    }
    usage.service.tier = tier(ORIGIN, response);
    Some(usage)
}

/// Takes an output that leaves out the reasoning, see [`usage::reasoning_apart`].
fn take_visible(reader: &mut Reader) -> Option<u64> {
    let [input, output] = [
        ["input_tokens", "prompt_tokens"],
        ["output_tokens", "completion_tokens"],
    ]
    .map(|names| names.into_iter().find(|name| reader.peek(name).is_some()));
    let output = output?;
    let reasoning = OUTPUT_NAMES
        .iter()
        .find_map(|name| reader.peek(name)?.get("reasoning_tokens"));
    let apart = usage::reasoning_apart([
        reader.peek(input?),
        reader.peek(output),
        reasoning,
        reader.peek("total_tokens"),
    ])?;
    usage::take_visible(reader, output, apart)
}

fn read_object(object: Object) -> Usage {
    let mut reader = Reader::new(object);
    let visible = take_visible(&mut reader);
    let mut counts = usage::read(TOTALS, &mut reader);
    counts.output = counts.output.or(visible);
    let details = INPUT_NAMES.iter().find_map(|name| {
        reader.group(name, |details| {
            let mut counts = usage::read(INPUT, details);
            take_aliases(details, &mut counts);
            counts
        })
    });
    if let Some(details) = details {
        counts = TokenCounts {
            input: counts.input,
            output: counts.output,
            ..details
        };
    }
    let details = OUTPUT_NAMES
        .iter()
        .find_map(|name| reader.group(name, |details| usage::read(OUTPUT, details)));
    if let Some(details) = details {
        counts.reasoning = details.reasoning;
        counts.safety = details.safety;
        counts.accepted_prediction = details.accepted_prediction;
        counts.rejected_prediction = details.rejected_prediction;
        counts.output_by_medium = details.output_by_medium;
    }
    take_aliases(&mut reader, &mut counts);
    take_total(&mut reader, &counts);
    let mut tools = Vec::new();
    for (name, members) in CALLS {
        reader.group(name, |calls| {
            for (key, tool) in *members {
                take_calls(calls, key, tool, &mut tools);
            }
        });
    }
    Usage {
        counts,
        tools,
        native: Some(Native::new(ORIGIN, reader.finish())),
        ..Usage::default()
    }
}

fn take_aliases(reader: &mut Reader, counts: &mut TokenCounts) {
    for (alias, (_, field)) in ALIASES {
        if field(counts).is_none() {
            *field(counts) = reader.take(alias, count);
        }
    }
}

/// Takes a total that only repeats its parts.
fn take_total(reader: &mut Reader, counts: &TokenCounts) {
    let sum = total(counts);
    let _ = reader.take("total_tokens", |value| {
        (value.as_u64() == sum).then_some(()).ok_or(value)
    });
}

fn total(counts: &TokenCounts) -> Option<u64> {
    Some(counts.input? + counts.output?)
}

fn entry<'a>(tools: &'a mut Vec<ToolUsage>, tool: &BuiltinTool) -> &'a mut ToolUsage {
    let at = tools.iter().position(|usage| usage.tool == *tool);
    let at = at.unwrap_or_else(|| {
        tools.push(ToolUsage {
            tool: tool.clone(),
            calls: None,
            sessions: None,
            minutes: None,
            tokens: None,
        });
        tools.len() - 1
    });
    &mut tools[at]
}

/// Takes the number of calls, unless another member counted them differently.
fn take_calls(reader: &mut Reader, key: &str, tool: &BuiltinTool, tools: &mut Vec<ToolUsage>) {
    let known = tools
        .iter()
        .find(|usage| usage.tool == *tool)
        .and_then(|usage| usage.calls);
    let calls = reader.take(key, |value| match value.as_u64() {
        Some(calls) if known.is_none_or(|known| known == calls) => Ok(calls),
        _ => Err(value),
    });
    if calls.is_some() {
        entry(tools, tool).calls = calls;
    }
}

/// Writes the usage into the response object that has the layout `response`.
pub(super) fn write(usage: Usage, response: &Layout, object: &mut Object, losses: &mut Losses) {
    let foreign = response.is_empty();
    let own = usage
        .native
        .as_ref()
        .is_some_and(|native| native.origin() == ORIGIN);
    let runs = (!own).then(|| usage.total());
    let Usage {
        counts,
        // Part of the total.
        iterations: _,
        tools,
        service,
        native,
    } = usage;
    let Service {
        tier,
        // Members of another protocol without a counterpart.
        speed: _,
        region: _,
    } = service;
    let mut counts = runs.unwrap_or(counts);
    write_tier(tier, response, object, losses);
    let layout = native.and_then(|native| native.into_layout(ORIGIN));
    if let Some(groups) = response.nested(TOOLS) {
        object.put(TOOLS, write_tools(&tools, groups));
    }
    if layout.is_none() {
        if !foreign || counts.input.or(counts.output).is_none() {
            return;
        }
        // Clients expect both. The provider leaves out the output of a blocked prompt, for example.
        counts.input.get_or_insert(0);
        counts.output.get_or_insert(0);
    }
    let layout = layout.unwrap_or_default();
    object.put("usage", write_object(&counts, &tools, layout));
}

fn write_tier(tier: Option<Tier>, response: &Layout, object: &mut Object, losses: &mut Losses) {
    let Some(tier) = tier else { return };
    let native = response.token("service_tier", |name| Tier::read(ORIGIN, name) == tier);
    match native.or_else(|| tier.reported(ORIGIN)) {
        Some(name) => object.put("service_tier", name),
        None => losses.add(Owner::Request, None, "service.tier"),
    }
}

fn calls_of(tools: &[ToolUsage], tool: &BuiltinTool) -> Option<u64> {
    tools.iter().find(|usage| usage.tool == *tool)?.calls
}

fn write_tools(tools: &[ToolUsage], layout: &Layout) -> Object {
    let mut object = Map::new();
    if layout.nested(SEARCHES).is_some() {
        let mut searches = Map::new();
        searches.put_some(SEARCH_CALLS, calls_of(tools, &BuiltinTool::WebSearch));
        object.put(SEARCHES, searches);
    }
    let images = tools
        .iter()
        .find(|usage| usage.tool == BuiltinTool::ImageGeneration)
        .and_then(|usage| usage.tokens.as_deref());
    if let (Some(layout), Some(counts)) = (layout.nested(IMAGES), images) {
        let mut images = usage::write(IMAGE_RUN, counts, layout);
        if layout.is_typed("total_tokens") {
            images.put_some("total_tokens", total(counts));
        }
        object.put(IMAGES, images);
    }
    object
}

fn write_object(counts: &TokenCounts, tools: &[ToolUsage], layout: Layout) -> Object {
    let foreign = layout.is_empty();
    let empty = Layout::default();
    let nested = |name| layout.nested(name).unwrap_or(&empty);
    let mut shown = counts.clone();
    usage::restore_visible(&layout, "output_tokens", &mut shown);
    let mut object = usage::write(TOTALS, &shown, &layout);
    let mut input = usage::write(INPUT, counts, nested(INPUT_DETAILS));
    let mut output = usage::write(OUTPUT, counts, nested(OUTPUT_DETAILS));
    if foreign {
        // Clients of this protocol expect these also when the provider counts none.
        for key in ["cached_tokens", "cache_write_tokens"] {
            input.entry(key).or_insert_with(|| 0.into());
        }
        output.entry("reasoning_tokens").or_insert_with(|| 0.into());
    }
    for (name, details) in [(INPUT_DETAILS, input), (OUTPUT_DETAILS, output)] {
        if !details.is_empty() {
            object.put(name, details);
        }
    }
    if foreign || layout.is_typed("total_tokens") {
        object.put_some("total_tokens", total(counts));
    }
    for (name, members) in CALLS {
        let Some(group) = layout.nested(name) else {
            continue;
        };
        let mut calls = Map::new();
        for (key, tool) in members.iter().filter(|(key, _)| group.is_typed(key)) {
            calls.put_some(key, calls_of(tools, tool));
        }
        object.put(name, calls);
    }
    layout.fill(object)
}
