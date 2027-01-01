//! Usage of the endpoints whose bodies pass through without URP.

use crate::urp::{MediumCounts, TokenCounts, Usage};
use serde_json::Value;

type Medium = (&'static str, fn(&mut MediumCounts) -> &mut Option<u64>);

/// The names in the lists of Gemini. OpenAI and OpenRouter add `_tokens`.
const MEDIA: [Medium; 6] = [
    ("text", |counts| &mut counts.text),
    ("image", |counts| &mut counts.image),
    ("audio", |counts| &mut counts.audio),
    ("video", |counts| &mut counts.video),
    ("document", |counts| &mut counts.document),
    ("file", |counts| &mut counts.document),
];

/// Reads the usage of an embeddings, rerank, image or decision body. The names are those of Chat
/// Completions, of Responses, of Cohere rerank (`meta.tokens` / `meta.billed_units`), or of one
/// of the APIs of Gemini, whichever the provider took.
pub(crate) fn read_usage(body: &Value) -> Option<Usage> {
    let usage = body
        .get("usage")
        .or_else(|| body.get("usageMetadata"))
        .or_else(|| body.pointer("/meta/tokens"))
        .or_else(|| body.pointer("/meta/billed_units"))?;
    let details = |names: [&str; 2]| names.iter().find_map(|name| usage.get(name));
    let input = details(["input_tokens_details", "prompt_tokens_details"]).unwrap_or(&Value::Null);
    let output =
        details(["output_tokens_details", "completion_tokens_details"]).unwrap_or(&Value::Null);
    let lifetimes = &input["cache_write_tokens_details"];
    let by_modality = details(["input_tokens_by_modality", "promptTokenDetails"]);
    let output_tokens = count(
        usage,
        &["output_tokens", "completion_tokens", "total_output_tokens"],
    );
    let input_tokens = count(
        usage,
        &[
            "input_tokens",
            "prompt_tokens",
            "total_input_tokens",
            "promptTokenCount",
        ],
    )
    .or_else(|| {
        output_tokens
            .is_none()
            .then(|| count(usage, &["total_tokens"]))
            .flatten()
    });
    let counts = TokenCounts {
        input: input_tokens,
        output: output_tokens,
        cache_read: count(input, &["cached_tokens", "cache_read_tokens"])
            .or_else(|| count(usage, &["total_cached_tokens"])),
        cache_write: count(input, &["cache_write_tokens", "cache_creation_tokens"]),
        cache_write_30m: count(lifetimes, &["ttl_30m_tokens"]),
        cache_write_12h: count(lifetimes, &["ttl_12h_tokens"]),
        reasoning: count(output, &["reasoning_tokens"]),
        input_by_medium: match by_modality {
            Some(list) => read_list(list),
            None => read_members(input),
        },
        cache_read_by_medium: usage.get("cached_tokens_by_modality").and_then(read_list),
        ..TokenCounts::default()
    };
    Some(Usage {
        counts,
        ..Usage::default()
    })
}

fn count(object: &Value, names: &[&str]) -> Option<u64> {
    names.iter().find_map(|name| match object.get(name)? {
        Value::String(text) => text.trim().parse().ok(),
        value => value.as_u64(),
    })
}

/// A list can name a modality twice, when it covers several calls.
fn read_list(list: &Value) -> Option<MediumCounts> {
    let mut counts = MediumCounts::default();
    for entry in list.as_array()? {
        let name = entry.get("modality").and_then(Value::as_str)?;
        let known = MEDIA
            .into_iter()
            .find(|(known, _)| known.eq_ignore_ascii_case(name));
        let (Some((_, field)), Some(tokens)) = (known, count(entry, &["tokens", "tokenCount"]))
        else {
            continue;
        };
        *field(&mut counts).get_or_insert(0) += tokens;
    }
    (counts != MediumCounts::default()).then_some(counts)
}

fn read_members(details: &Value) -> Option<MediumCounts> {
    let mut counts = MediumCounts::default();
    for (name, field) in MEDIA {
        if let Some(tokens) = count(details, &[&format!("{name}_tokens")]) {
            *field(&mut counts) = Some(tokens);
        }
    }
    (counts != MediumCounts::default()).then_some(counts)
}
