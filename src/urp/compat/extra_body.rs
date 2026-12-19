use crate::urp::{ProviderProtocol, UrpRequest, is_internal_key};
use serde_json::Value;

/// Default upstream extra_body field whitelists per provider type.
///
/// Fields that the URP request decoder already extracts into typed struct
/// fields (model, stream, temperature, etc.) are NOT in extra_body at all;
/// these lists cover only the keys that remain in `UrpRequest.extra_body`
/// and are safe to forward to the given upstream API.
const EXTRA_WHITELIST_CHAT_COMPLETION: &[&str] = &[
    "audio",
    "frequency_penalty",
    "function_call",
    "functions",
    "logit_bias",
    "logprobs",
    "top_logprobs",
    "max_completion_tokens",
    "max_tokens",
    "metadata",
    "moderation",
    "n",
    "presence_penalty",
    "prompt_cache_options",
    "safety_identifier",
    "seed",
    "service_tier",
    "stop",
    "stream_options",
    "store",
    "web_search_options",
    "parallel_tool_calls",
    "debug",
    "image_config",
    "modalities",
    "cache_control",
    "top_k",
    "top_a",
    "min_p",
    "repetition_penalty",
    "prediction",
    "prompt_cache_key",
    "prompt_cache_retention",
    "route",
    "structured_outputs",
    "verbosity",
    // OpenRouter / third-party extension fields
    "provider",
    "plugins",
    "session_id",
    "stop_server_tools_when",
    "trace",
    "thinking",
    "reasoning_format",
    "enable_thinking",
    "thinking_budget",
    "title",
    "safety_check",
    "include_reasoning",
    "user_id",
    // Vercel AI Gateway; the Chat encoder emits it only for the vercel dialect (PC0b).
    "providerOptions",
];

const EXTRA_WHITELIST_RESPONSES: &[&str] = &[
    "access_programs",
    "background",
    "client_metadata",
    "context_management",
    "image",
    "include",
    "instructions",
    "metadata",
    "max_tool_calls",
    "moderation",
    "multi_agent",
    "parallel_tool_calls",
    "prompt",
    "prompt_cache_key",
    "prompt_cache_options",
    "prompt_cache_retention",
    "request_country",
    "safety_identifier",
    "service_tier",
    "storage_routing",
    "store",
    "stream_options",
    "text",
    "top_logprobs",
    "truncation",
];

const EXTRA_WHITELIST_ANTHROPIC: &[&str] = &[
    "billing_policy",
    "cache_control",
    "compaction",
    "container",
    "context_management",
    "diagnostics",
    "fallback_credit_token",
    "fallbacks",
    "inference_geo",
    "max_tokens",
    "mcp_servers",
    "metadata",
    "output_config",
    "safeguards",
    "safety_check",
    "service_tier",
    "speed",
    "stop_sequences",
    "thread",
    "title",
    "top_k",
];

const EXTRA_WHITELIST_GEMINI: &[&str] = &[
    "cacheControl",
    "generationConfig",
    "safetySettings",
    "cachedContent",
    "labels",
    "continuationToken",
    "serviceTier",
    "store",
    "toolConfig",
    // Mapped to `serviceTier` by the Gemini encoder.
    "service_tier",
    // Mapped to `labels.safety_identifier` by the Gemini encoder.
    "safety_identifier",
];

const EXTRA_WHITELIST_OPENAI_IMAGE: &[&str] = &[
    "complexity",
    "frame_count",
    "frame_duration_ms",
    "svg",
    "safety_identifier",
    "size",
    "quality",
    "style",
    "response_format",
    "n",
    "background",
    "output_format",
    "output_compression",
    "moderation",
    "user",
    "partial_images",
    "input_fidelity",
];

const EXTRA_WHITELIST_OPENROUTER_IMAGE: &[&str] = &[
    "n",
    "resolution",
    "aspect_ratio",
    "size",
    "quality",
    "output_format",
    "background",
    "output_compression",
    "seed",
    "user",
    "provider",
];

fn default_extra_whitelist(protocol: ProviderProtocol) -> &'static [&'static str] {
    match protocol {
        ProviderProtocol::ChatCompletion => EXTRA_WHITELIST_CHAT_COMPLETION,
        ProviderProtocol::Responses => EXTRA_WHITELIST_RESPONSES,
        ProviderProtocol::Messages => EXTRA_WHITELIST_ANTHROPIC,
        ProviderProtocol::Gemini => EXTRA_WHITELIST_GEMINI,
        ProviderProtocol::OpenaiImage => EXTRA_WHITELIST_OPENAI_IMAGE,
        ProviderProtocol::OpenrouterImage => EXTRA_WHITELIST_OPENROUTER_IMAGE,
        // Replicate model input schemas are model-specific; whitelist is
        // handled inside the encoder by routing fields into `input`.
        ProviderProtocol::Replicate => &["*"],
    }
}

/// Default-whitelist entries with protocol-specific schema or semantics.
fn same_family_extra_fields(protocol: ProviderProtocol) -> &'static [&'static str] {
    match protocol {
        ProviderProtocol::ChatCompletion => &[
            "enable_thinking",
            "reasoning_format",
            "safety_check",
            "thinking_budget",
            "title",
        ],
        ProviderProtocol::Responses => &["client_metadata", "image", "multi_agent"],
        ProviderProtocol::Messages => &[
            "billing_policy",
            "compaction",
            "context_management",
            "diagnostics",
            "fallback_credit_token",
            "fallbacks",
            "mcp_servers",
            "safeguards",
            "safety_check",
            "speed",
            "thread",
            "title",
        ],
        ProviderProtocol::Gemini => &["cacheControl", "store", "toolConfig"],
        _ => &[],
    }
}

/// Parses one whitelist entry (`field`, `!field`, `*`, `!*`) and rejects blank or reserved keys.
pub(crate) fn parse_whitelist_entry(entry: &str) -> Option<(&str, bool)> {
    let trimmed = entry.trim();
    let (field, allow) = trimmed
        .strip_prefix('!')
        .map_or((trimmed, true), |field| (field.trim(), false));
    (!field.is_empty() && !entry.contains("_monoize_")).then_some((field, allow))
}

/// Applies the last matching entry in the merged global/provider list to each field.
/// Internal bookkeeping remains available to adapters but is never encoded on the wire.
pub fn filter_extra_body_for_provider(
    req: &mut UrpRequest,
    protocol: ProviderProtocol,
    same_family: bool,
    entries: &[String],
) {
    let defaults = default_extra_whitelist(protocol);
    let same_family_only = same_family_extra_fields(protocol);
    req.extra_body.retain(|key, _| {
        is_internal_key(key)
            || entries
                .iter()
                .rev()
                .find_map(|entry| {
                    let (field, allow) = parse_whitelist_entry(entry)?;
                    (field == "*" || field == key).then_some(allow)
                })
                .unwrap_or_else(|| {
                    (defaults.contains(&"*") || defaults.contains(&key.as_str()))
                        && (same_family || !same_family_only.contains(&key.as_str()))
                })
    });
    // Never forward client-supplied external Responses state references, even
    // when a channel configures a wildcard extra_fields_whitelist. Verified
    // local continuations inject upstream `previous_response_id` after encode.
    if protocol == ProviderProtocol::Responses {
        req.extra_body.remove("previous_response_id");
        req.extra_body.remove("conversation");
    }
    // Responses model modes do not name thinking types on other protocols.
    if !same_family
        && let Some(reasoning) = &mut req.reasoning
        && let Some(mode) = &reasoning.mode
        && matches!(mode.as_str(), "standard" | "pro")
    {
        reasoning.mode = None;
    }
    // Responses accepts `stream_options` but not the Chat member `include_usage`.
    if !same_family
        && protocol == ProviderProtocol::Responses
        && let Some(Value::Object(options)) = req.extra_body.get_mut("stream_options")
    {
        options.remove("include_usage");
        if options.is_empty() {
            req.extra_body.remove("stream_options");
        }
    }
}
