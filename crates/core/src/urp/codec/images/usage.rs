//! Token counts of an image model.

use super::openai::ORIGIN;
use crate::urp::{
    BuiltinTool, Layout, MediumCounts, Native, Protocol, Reader, Service, TokenCounts, Usage,
    codec::usage::{self, Group, count},
    codec::value::{Object, Parsed, Put},
};
use serde_json::Value;

/// The details of the input hold an object of their own, so they have a table of their own.
const INPUT: &str = "input_tokens_details";

const OPENAI: &[Group] = &[
    (
        "",
        &[
            ("input_tokens", |counts| &mut counts.input),
            ("output_tokens", |counts| &mut counts.output),
        ],
    ),
    (
        "output_tokens_details",
        &[
            ("text_tokens", |counts| &mut output(counts).text),
            ("image_tokens", |counts| &mut output(counts).image),
            ("reasoning_tokens", |counts| &mut counts.reasoning),
        ],
    ),
];

const OPENAI_INPUT: &[Group] = &[
    (
        "",
        &[
            ("text_tokens", |counts| &mut input(counts).text),
            ("image_tokens", |counts| &mut input(counts).image),
            ("cached_tokens", |counts| &mut counts.cache_read),
        ],
    ),
    (
        "cached_tokens_details",
        &[
            ("text_tokens", |counts| &mut cached(counts).text),
            ("image_tokens", |counts| &mut cached(counts).image),
        ],
    ),
];

/// OpenRouter counts like Chat, and so do some providers that otherwise follow OpenAI.
const CHAT: &[Group] = &[
    (
        "",
        &[
            ("prompt_tokens", |counts| &mut counts.input),
            ("completion_tokens", |counts| &mut counts.output),
        ],
    ),
    (
        "prompt_tokens_details",
        &[
            ("text_tokens", |counts| &mut input(counts).text),
            ("image_tokens", |counts| &mut input(counts).image),
            ("cached_tokens", |counts| &mut counts.cache_read),
            ("cache_write_tokens", |counts| &mut counts.cache_write),
        ],
    ),
    (
        "completion_tokens_details",
        &[
            ("text_tokens", |counts| &mut output(counts).text),
            ("image_tokens", |counts| &mut output(counts).image),
            ("reasoning_tokens", |counts| &mut counts.reasoning),
        ],
    ),
];

fn input(counts: &mut TokenCounts) -> &mut MediumCounts {
    counts.input_by_medium.get_or_insert_default()
}

fn output(counts: &mut TokenCounts) -> &mut MediumCounts {
    counts.output_by_medium.get_or_insert_default()
}

fn cached(counts: &mut TokenCounts) -> &mut MediumCounts {
    counts.cache_read_by_medium.get_or_insert_default()
}

pub(super) fn total(counts: &TokenCounts) -> Option<u64> {
    Some(counts.input? + counts.output?)
}

/// Takes the total, unless it says something else than the counts.
pub(super) fn take_total(reader: &mut Reader, counts: &TokenCounts) {
    let sum = total(counts);
    let _ = reader.take("total_tokens", |value| {
        if sum.is_some() && count(value.clone()).ok() == sum {
            Ok(())
        } else {
            Err(value)
        }
    });
}

pub(super) fn read(origin: Protocol, value: Value) -> Parsed<Usage> {
    let Value::Object(object) = value else {
        return Err(value);
    };
    let mut reader = Reader::new(object);
    let counts = if reader.peek("prompt_tokens").is_some() {
        usage::read(CHAT, &mut reader)
    } else {
        let details = reader.group(INPUT, |details| usage::read(OPENAI_INPUT, details));
        let details = details.unwrap_or_default();
        TokenCounts {
            input_by_medium: details.input_by_medium,
            cache_read: details.cache_read,
            cache_read_by_medium: details.cache_read_by_medium,
            ..usage::read(OPENAI, &mut reader)
        }
    };
    take_total(&mut reader, &counts);
    Ok(Usage {
        counts,
        iterations: Vec::new(),
        tools: Vec::new(),
        service: Service::default(),
        native: Some(Native::new(origin, reader.finish())),
    })
}

/// Writes the counts for the client. `words_only` tells that the request had no picture.
///
/// The protocol requires the input by medium. When nobody knows it, the client gets no usage,
/// because it would take a made-up split for a report.
pub(super) fn write(usage: Usage, words_only: bool) -> Option<Value> {
    let Usage {
        counts,
        // The totals include every run.
        iterations: _,
        tools,
        service: _,
        native,
    } = usage;
    if let Some(layout) = native.and_then(|native| native.into_layout(ORIGIN)) {
        let object = write_counts(&counts, &layout);
        return Some(Value::Object(layout.fill(object)));
    }
    let drawn = tools
        .into_iter()
        .find(|usage| usage.tool == BuiltinTool::ImageGeneration)
        .and_then(|usage| usage.tokens);
    let counts = drawn.map_or(counts, |tokens| *tokens);
    let words = MediumCounts {
        text: counts.input,
        image: Some(0),
        ..MediumCounts::default()
    };
    let by_medium = split(counts.input_by_medium, counts.input);
    let counts = TokenCounts {
        input: counts.input,
        output: counts.output,
        input_by_medium: Some(by_medium.or(words_only.then_some(words))?),
        // Nothing requires this split, so it only repeats what the provider reported.
        output_by_medium: counts
            .output_by_medium
            .filter(|output| output.text.is_some() && output.image.is_some()),
        cache_read: counts.cache_read.filter(|cached| *cached > 0),
        cache_read_by_medium: counts.cache_read_by_medium,
        ..TokenCounts::default()
    };
    total(&counts)?;
    Some(Value::Object(write_counts(&counts, &Layout::default())))
}

fn write_counts(counts: &TokenCounts, layout: &Layout) -> Object {
    let mut object = if layout.get("prompt_tokens").is_some() {
        usage::write(CHAT, counts, layout)
    } else {
        let mut object = usage::write(OPENAI, counts, layout);
        let details = layout.nested(INPUT).cloned().unwrap_or_default();
        let details = usage::write(OPENAI_INPUT, counts, &details);
        if !details.is_empty() {
            object.put(INPUT, details);
        }
        object
    };
    if layout.is_empty() || layout.is_typed("total_tokens") {
        object.put_some("total_tokens", total(counts));
    }
    object
}

/// The counts of text and images, when they are known. One that makes up the total leaves nothing
/// for the other.
fn split(counts: Option<MediumCounts>, total: Option<u64>) -> Option<MediumCounts> {
    let MediumCounts { text, image, .. } = counts?;
    let rest = |known: Option<u64>| known.is_some_and(|known| Some(known) == total).then_some(0);
    Some(MediumCounts {
        text: Some(text.or_else(|| rest(image))?),
        image: Some(image.or_else(|| rest(text))?),
        ..MediumCounts::default()
    })
}
