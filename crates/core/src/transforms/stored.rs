//! Rules as an operator or a user stores them.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Request,
    Response,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransformScope {
    Provider,
    Global,
    ApiKey,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransformRuleConfig {
    pub transform: String,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub models: Option<Vec<String>>,
    pub phase: Phase,
    #[serde(default)]
    pub config: Value,
}

fn default_enabled() -> bool {
    true
}

const STRIP_BILLING_HEADER: &str = "prompt_strip_anthropic_billing_header";

/// Canonicalization map for historical transform IDs; everything else
/// (including already-canonical IDs and unknown IDs) is returned unchanged.
pub const HISTORICAL_TRANSFORM_ID_MAP: &[(&str, &str)] = &[
    ("append_empty_user_message", "prompt_append_empty_user"),
    (
        "assistant_markdown_images_to_output",
        "image_markdown_to_output",
    ),
    (
        "assistant_output_images_to_markdown",
        "image_output_to_markdown",
    ),
    ("auto_cache_openai", "cache_openai_prompt"),
    ("auto_cache_openai_prompt", "cache_openai_prompt"),
    ("auto_cache_openai_prompt_key", "cache_openai_prompt"),
    ("auto_cache_openai_tool_use", "cache_openai_tool_use"),
    ("auto_cache_system", "cache_anthropic_system"),
    ("auto_cache_tool_use", "cache_anthropic_tool_use"),
    ("auto_cache_user_id", "cache_user_id"),
    ("compress_assistant_output_images", "image_compress_output"),
    ("compress_user_message_images", "image_compress_input"),
    ("developer_to_system_role", "role_developer_to_system"),
    (
        "enable_openai_image_generation_tool",
        "image_enable_openai_generation_tool",
    ),
    ("force_stream", "stream_force"),
    ("inject_system_prompt", "prompt_inject_system"),
    ("merge_consecutive_roles", "role_merge_consecutive"),
    ("openai_prompt_cache", "cache_openai_prompt"),
    ("override_max_tokens", "field_override_max_tokens"),
    (
        "plaintext_reasoning_to_summary",
        "reasoning_content_to_summary",
    ),
    ("reasoning_content_delta", "reasoning_inject_content_field"),
    ("remove_anthropic_billing_header", STRIP_BILLING_HEADER),
    ("remove_anthropic_billing_headers", STRIP_BILLING_HEADER),
    ("remove_field", "field_remove"),
    ("set_field", "field_set"),
    ("split_sse_frames", "stream_split_sse_frames"),
    ("strip_anthropic_billing_header", STRIP_BILLING_HEADER),
    ("strip_anthropic_billing_headers", STRIP_BILLING_HEADER),
    ("strip_claude_code_billing_header", STRIP_BILLING_HEADER),
    ("strip_encrypted_reasoning", "reasoning_strip_encrypted"),
    ("strip_input_reasoning", "reasoning_strip_input"),
    (
        "strip_orphaned_tool_use",
        "prompt_strip_orphaned_tool_calls",
    ),
    ("strip_reasoning", "reasoning_strip_output"),
    ("system_to_developer_role", "role_system_to_developer"),
    ("think_xml_to_reasoning", "reasoning_from_think_xml"),
];

pub fn canonical_transform_id(transform: &str) -> &str {
    HISTORICAL_TRANSFORM_ID_MAP
        .iter()
        .find(|(historical, _)| *historical == transform)
        .map(|(_, canonical)| *canonical)
        .unwrap_or(transform)
}

/// Normalize historical IDs and config keys, returning whether the rule changed.
pub fn canonicalize_transform_rule(rule: &mut TransformRuleConfig) -> bool {
    let canonical = canonical_transform_id(&rule.transform);
    let config_changed = matches!(canonical, "image_compress_input" | "image_compress_output")
        && crate::media::canonicalize_image_compress_value(&mut rule.config);
    if canonical == rule.transform {
        return config_changed;
    }
    rule.transform = canonical.to_string();
    true
}

pub fn canonicalize_transform_rules(rules: &mut [TransformRuleConfig]) -> bool {
    // `Iterator::any` would short-circuit on the first rewritten rule and leave
    // later stale rules untouched, so every rule must be visited unconditionally.
    let mut changed = false;
    for rule in rules.iter_mut() {
        changed |= canonicalize_transform_rule(rule);
    }
    changed
}

pub type LocalizedText = &'static [(&'static str, &'static str)];

#[derive(Debug, thiserror::Error)]
pub enum TransformError {
    #[error("invalid config: {0}")]
    InvalidConfig(String),
    #[error("transform not found: {0}")]
    NotFound(String),
    #[error("transform apply failed: {0}")]
    Apply(String),
}

/// Fixed namespace prefix for dynamically registered custom transforms
/// (CJS-ID-1). Built-in canonical IDs can never collide with it because TF-14
/// forbids `:` in canonical IDs.
pub const CUSTOM_TRANSFORM_ID_PREFIX: &str = "js:";

#[derive(Debug, Clone, Copy)]
pub struct TransformTarget {
    pub provider_type: crate::config::ProviderType,
    pub supports_explicit_cache_breakpoints: bool,
}

pub fn model_glob_match(pattern: &str, model: &str) -> bool {
    crate::glob::case_sensitive_glob_match(pattern, model)
}
