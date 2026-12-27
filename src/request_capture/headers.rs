//! Which headers a capture shows. An operator or a client can put a secret under any name, so only
//! names that are known to be harmless keep their value.

use super::queue::Headers;
use axum::http::HeaderMap;

const HARMLESS: &[&str] = &[
    "accept",
    "accept-encoding",
    "accept-language",
    "anthropic-beta",
    "anthropic-version",
    "cache-control",
    "cf-ray",
    "content-encoding",
    "content-length",
    "content-type",
    "date",
    "openai-beta",
    "openai-model",
    "openai-processing-ms",
    "openai-version",
    "originator",
    "request-id",
    "retry-after",
    "retry-after-ms",
    "server",
    "transfer-encoding",
    "user-agent",
    "vary",
    "via",
    "x-max-multiplier",
    "x-request-id",
    "x-should-retry",
];

const HARMLESS_PREFIXES: &[&str] = &["anthropic-ratelimit-", "x-ratelimit-", "x-stainless-"];

pub(super) fn shown(headers: &HeaderMap) -> Headers {
    headers
        .iter()
        .map(|(name, value)| {
            let name = name.as_str();
            let is_harmless = HARMLESS.contains(&name)
                || HARMLESS_PREFIXES
                    .iter()
                    .any(|prefix| name.starts_with(prefix));
            let value = is_harmless
                .then(|| value.to_str().ok().map(str::to_owned))
                .flatten();
            (name.to_owned(), value)
        })
        .collect()
}
