//! Usage of the endpoints whose bodies pass through without URP.

use crate::urp::{TokenCounts, Usage};
use serde_json::Value;

/// Reads the `usage` object of an embeddings, image or decision body. The names are those of Chat
/// Completions or of Responses, whichever the provider took.
pub(crate) fn read_usage(body: &Value) -> Option<Usage> {
    let usage = body.get("usage")?;
    let count = |object: &Value, names: &[&str]| {
        names.iter().find_map(|name| match object.get(name)? {
            Value::String(text) => text.trim().parse().ok(),
            value => value.as_u64(),
        })
    };
    let details = |names: [&str; 2]| names.iter().find_map(|name| usage.get(name));
    let input = details(["input_tokens_details", "prompt_tokens_details"]).unwrap_or(&Value::Null);
    let output =
        details(["output_tokens_details", "completion_tokens_details"]).unwrap_or(&Value::Null);
    let lifetimes = &input["cache_write_tokens_details"];
    let counts = TokenCounts {
        input: count(usage, &["input_tokens", "prompt_tokens"]),
        output: count(usage, &["output_tokens", "completion_tokens"]),
        cache_read: count(input, &["cached_tokens", "cache_read_tokens"]),
        cache_write: count(input, &["cache_write_tokens", "cache_creation_tokens"]),
        cache_write_30m: count(lifetimes, &["ttl_30m_tokens"]),
        cache_write_12h: count(lifetimes, &["ttl_12h_tokens"]),
        reasoning: count(output, &["reasoning_tokens"]),
        ..TokenCounts::default()
    };
    Some(Usage {
        counts,
        ..Usage::default()
    })
}
