use super::types::*;
use crate::legacy_transform_migration::{validate_capability_overrides, validate_downstream_wire};
use crate::settings::validate_extra_fields_whitelist;
use crate::urp::encode::openai_chat::ChatDialect;
use std::collections::{BTreeMap, HashSet};

/// CP-INV-15: reserved header names that must not be overridden by Channel extras.
const EXTRA_HEADERS_RESERVED: &[&str] = &[
    "authorization",
    "host",
    "content-length",
    "content-type",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "upgrade",
    "expect",
    "te",
    "trailer",
];

const EXTRA_HEADERS_MAX_ENTRIES: usize = 16;
const EXTRA_HEADERS_MAX_KEY_LEN: usize = 128;
const EXTRA_HEADERS_MAX_VALUE_LEN: usize = 4096;

fn validate_channel_extra_headers(
    channel_name: &str,
    headers: &BTreeMap<String, String>,
) -> Result<(), String> {
    if headers.len() > EXTRA_HEADERS_MAX_ENTRIES {
        return Err(format!(
            "channel '{channel_name}' extra_headers must contain at most {EXTRA_HEADERS_MAX_ENTRIES} entries"
        ));
    }
    let mut seen_lower: HashSet<String> = HashSet::new();
    for (key, value) in headers {
        let trimmed = key.trim();
        if trimmed.is_empty() {
            return Err(format!(
                "channel '{channel_name}' extra_headers key must not be empty"
            ));
        }
        if trimmed.len() > EXTRA_HEADERS_MAX_KEY_LEN {
            return Err(format!(
                "channel '{channel_name}' extra_headers key exceeds {EXTRA_HEADERS_MAX_KEY_LEN} characters"
            ));
        }
        let valid_token = trimmed.bytes().all(|byte| {
            matches!(byte,
                b'!' | b'#' | b'$' | b'%' | b'&' | b'\'' | b'*' | b'+' | b'-' | b'.'
                | b'^' | b'_' | b'`' | b'|' | b'~'
                | b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z')
        });
        if !valid_token {
            return Err(format!(
                "channel '{channel_name}' extra_headers key '{trimmed}' contains invalid characters"
            ));
        }
        let lower = trimmed.to_ascii_lowercase();
        // Case-insensitive duplicate keys would make the effective value ambiguous.
        if !seen_lower.insert(lower.clone()) {
            return Err(format!(
                "channel '{channel_name}' extra_headers contains duplicate key '{trimmed}'"
            ));
        }
        if EXTRA_HEADERS_RESERVED.contains(&lower.as_str()) {
            return Err(format!(
                "channel '{channel_name}' extra_headers key '{trimmed}' is reserved and must not be set"
            ));
        }
        if value.len() > EXTRA_HEADERS_MAX_VALUE_LEN {
            return Err(format!(
                "channel '{channel_name}' extra_headers value for '{trimmed}' exceeds {EXTRA_HEADERS_MAX_VALUE_LEN} characters"
            ));
        }
        if value.contains('\r') || value.contains('\n') {
            return Err(format!(
                "channel '{channel_name}' extra_headers value for '{trimmed}' must not contain CR or LF"
            ));
        }
    }
    Ok(())
}

/// CP-INV-16a: maps one Channel input to its stored dialect, or the rejection message.
pub fn channel_chat_dialect(
    input: &CreateMonoizeChannelInput,
) -> Result<Option<ChatDialect>, String> {
    if input.provider_type != MonoizeProviderType::ChatCompletion {
        return match input.chat_dialect {
            None => Ok(None),
            Some(_) => Err(format!(
                "channel '{}' chat_dialect is only valid for type chat_completion",
                input.name
            )),
        };
    }
    let Some(requested) = input.chat_dialect.as_deref() else {
        return Ok(Some(ChatDialect::Generic));
    };
    ChatDialect::from_str(requested).map(Some).ok_or_else(|| {
        format!(
            "channel '{}' has invalid chat_dialect '{requested}'; expected openai, deepseek, openrouter, vercel, or generic",
            input.name
        )
    })
}

fn validate_responses_options(
    api_type: Option<MonoizeProviderType>,
    options: ResponsesOptions,
) -> Result<(), (&'static str, &'static str)> {
    if api_type != Some(MonoizeProviderType::Responses) {
        return Err((
            "responses",
            "responses is only valid for the Responses API type",
        ));
    }
    if options.min_warm_connections > 0 {
        if options.dialect == ResponsesDialect::Codex {
            return Err((
                "responses.min_warm_connections",
                "min_warm_connections requires the standard dialect",
            ));
        }
        if options.transport == ResponsesTransport::Http {
            return Err((
                "responses.min_warm_connections",
                "http transport does not support warm WebSocket connections",
            ));
        }
        if options.min_warm_connections > 256 {
            return Err((
                "responses.min_warm_connections",
                "min_warm_connections must not exceed 256",
            ));
        }
    }
    if options.dialect == ResponsesDialect::Codex {
        if options.multiplex == Some(true) {
            return Err(("responses.multiplex", "codex does not support multiplex"));
        }
        if options.fork == Some(true) {
            return Err(("responses.fork", "codex does not support fork"));
        }
        if options.store_continuation {
            return Err((
                "responses.store_continuation",
                "codex does not support store_continuation",
            ));
        }
    }
    if let Some(ttl) = options.store_ttl_seconds {
        if !options.store_continuation {
            return Err((
                "responses.store_ttl_seconds",
                "store_ttl_seconds requires store_continuation",
            ));
        }
        if ttl == 0 || ttl > ResponsesOptions::MAX_STORE_TTL_SECONDS {
            return Err((
                "responses.store_ttl_seconds",
                "store_ttl_seconds must be between 1 and 31536000",
            ));
        }
    }
    if options.fork == Some(true)
        && (options.multiplex != Some(true) || options.continuation == Some(false))
    {
        return Err((
            "responses.fork",
            "fork requires multiplex=true and continuation must not be false",
        ));
    }
    if options.auto_prefix && options.continuation == Some(false) {
        return Err((
            "responses.auto_prefix",
            "auto_prefix cannot be enabled when continuation is false",
        ));
    }
    if options.transport == ResponsesTransport::Http
        && (options.multiplex == Some(true)
            || options.continuation == Some(true)
            || options.fork == Some(true)
            || options.auto_prefix)
    {
        return Err((
            "responses.transport",
            "http transport cannot enable multiplex, continuation, fork, or auto_prefix",
        ));
    }
    validate_named_streams(options)
}

fn validate_named_streams(options: ResponsesOptions) -> Result<(), (&'static str, &'static str)> {
    if !(1..=128).contains(&options.max_named_streams) {
        return Err((
            "responses.max_named_streams",
            "max_named_streams must be between 1 and 128",
        ));
    }
    if !(1..=options.max_named_streams).contains(&options.max_active_streams) {
        return Err((
            "responses.max_active_streams",
            "max_active_streams must be between 1 and max_named_streams",
        ));
    }
    if options.transport == ResponsesTransport::Http || options.dialect == ResponsesDialect::Codex {
        let defaults = ResponsesOptions::default();
        if options.max_named_streams != defaults.max_named_streams {
            return Err((
                "responses.max_named_streams",
                "custom max_named_streams requires standard WebSocket transport",
            ));
        }
        if options.max_active_streams != defaults.max_active_streams {
            return Err((
                "responses.max_active_streams",
                "custom max_active_streams requires standard WebSocket transport",
            ));
        }
    }
    if options.named_streams == ResponsesNamedStreams::Anonymize {
        return Ok(());
    }
    if options.transport == ResponsesTransport::Http {
        return Err((
            "responses.named_streams",
            "http transport requires named_streams=anonymize",
        ));
    }
    if options.named_streams == ResponsesNamedStreams::Preserve {
        if options.dialect == ResponsesDialect::Codex {
            return Err((
                "responses.named_streams",
                "codex does not support named_streams=preserve",
            ));
        }
        if options.multiplex == Some(false) {
            return Err((
                "responses.named_streams",
                "named_streams=preserve requires multiplex to not be false",
            ));
        }
    }
    Ok(())
}

pub(crate) fn validate_channel_options(
    channel_index: usize,
    channel: &CreateMonoizeChannelInput,
) -> Result<(), (String, &'static str)> {
    if let Some(options) = channel.responses.flatten() {
        validate_responses_options(Some(channel.provider_type), options)
            .map_err(|(field, message)| (format!("channels[{channel_index}].{field}"), message))?;
    }
    let overrides = channel.model_overrides.as_deref().unwrap_or_default();
    for (index, entry) in overrides.iter().enumerate() {
        let field_error = |field: std::fmt::Arguments<'_>, message| {
            (
                format!("channels[{channel_index}].model_overrides[{index}].{field}"),
                message,
            )
        };
        if entry
            .pattern
            .as_deref()
            .is_some_and(|pattern| pattern.trim().is_empty())
        {
            return Err(field_error(
                format_args!("pattern"),
                "pattern must not be empty",
            ));
        }
        if entry.pattern.is_none() && (entry.api_type.is_some() || entry.chat_dialect.is_some()) {
            return Err(field_error(
                format_args!("pattern"),
                "api_type and chat_dialect require a pattern",
            ));
        }
        if entry.chat_dialect.is_some()
            && entry.api_type != Some(MonoizeProviderType::ChatCompletion)
        {
            return Err(field_error(
                format_args!("chat_dialect"),
                "chat_dialect is only valid for api_type chat_completion",
            ));
        }
        if let Some(options) = entry.responses {
            validate_responses_options(entry.api_type, options)
                .map_err(|(field, message)| field_error(format_args!("{field}"), message))?;
        }
        if entry.api_type.is_none()
            && entry
                .capabilities
                .as_ref()
                .is_none_or(|patch| patch.is_empty())
        {
            return Err(field_error(
                format_args!("capabilities"),
                "entry must set api_type or non-empty capabilities",
            ));
        }
        if let Some(patch) = &entry.capabilities
            && let Err((field, message)) = patch.validate()
        {
            return Err(field_error(format_args!("capabilities.{field}"), message));
        }
    }
    Ok(())
}

fn validate_channel_models(channel: &CreateMonoizeChannelInput) -> Result<(), String> {
    let mut seen = HashSet::new();
    for model in channel.models.keys() {
        let model = model.trim();
        if model.is_empty() {
            return Err("model key must not be empty".to_string());
        }
        if !seen.insert(model) {
            return Err(format!(
                "channel '{}' has duplicate model '{}'",
                channel.name, model
            ));
        }
    }
    Ok(())
}

fn validate_channels(
    channels: &[CreateMonoizeChannelInput],
    require_api_key: bool,
) -> Result<(), String> {
    if channels.is_empty() {
        return Err("channels must not be empty".to_string());
    }
    if !channels.iter().any(|channel| !channel.models.is_empty()) {
        return Err("at least one channel must define a model".to_string());
    }
    let mut ids = HashSet::new();
    for (index, c) in channels.iter().enumerate() {
        if c.name.trim().is_empty() {
            return Err("channel name must not be empty".to_string());
        }
        if c.base_url.trim().is_empty() {
            return Err("channel base_url must not be empty".to_string());
        }
        if require_api_key {
            let key = c.api_key.as_deref().unwrap_or("");
            if key.trim().is_empty() {
                return Err("channel api_key must not be empty".to_string());
            }
        }
        if c.weight < 0 {
            return Err("channel weight must be >= 0".to_string());
        }
        if let Some(headers) = &c.extra_headers {
            validate_channel_extra_headers(&c.name, headers)?;
        }
        validate_channel_options(index, c)
            .map_err(|(param, message)| format!("{param}: {message}"))?;
        if let Some(v) = c.passive_failure_count_threshold_override
            && !(1..=i32::MAX as u32).contains(&v)
        {
            return Err(
                "channel passive_failure_count_threshold_override must be between 1 and 2147483647"
                    .to_string(),
            );
        }
        if let Some(v) = c.passive_cooldown_seconds_override
            && !(1..=i32::MAX as u64).contains(&v)
        {
            return Err(
                "channel passive_cooldown_seconds_override must be between 1 and 2147483647"
                    .to_string(),
            );
        }
        if let Some(v) = c.passive_window_seconds_override
            && !(1..=i32::MAX as u64).contains(&v)
        {
            return Err(
                "channel passive_window_seconds_override must be between 1 and 2147483647"
                    .to_string(),
            );
        }
        if let Some(v) = c.passive_rate_limit_cooldown_seconds_override
            && !(1..=i32::MAX as u64).contains(&v)
        {
            return Err(
                    "channel passive_rate_limit_cooldown_seconds_override must be between 1 and 2147483647".to_string(),
                );
        }
        if let Some(v) = c.active_probe_interval_seconds_override
            && !(1..=i32::MAX as u64).contains(&v)
        {
            return Err(
                "channel active_probe_interval_seconds_override must be between 1 and 2147483647"
                    .to_string(),
            );
        }
        if let Some(v) = c.active_probe_success_threshold_override
            && !(1..=i32::MAX as u32).contains(&v)
        {
            return Err(
                "channel active_probe_success_threshold_override must be between 1 and 2147483647"
                    .to_string(),
            );
        }
        if let Some(v) = c.affinity_idle_ttl_seconds_override
            && !(1..=i32::MAX as u64).contains(&v)
        {
            return Err(
                "channel affinity_idle_ttl_seconds_override must be between 1 and 2147483647"
                    .to_string(),
            );
        }
        if let Some(v) = c.affinity_failback_delay_seconds_override
            && v > i32::MAX as u64
        {
            return Err(
                "channel affinity_failback_delay_seconds_override must be between 0 and 2147483647"
                    .to_string(),
            );
        }
        validate_channel_models(c)?;
        if let Some(id) = &c.id
            && !ids.insert(id.clone())
        {
            return Err("duplicate channel id".to_string());
        }
    }
    Ok(())
}

pub(super) fn validate_create_provider_input(
    input: &CreateMonoizeProviderInput,
) -> Result<(), String> {
    if input.name.trim().is_empty() {
        return Err("provider name must not be empty".to_string());
    }
    validate_channels(&input.channels, true)?;
    validate_downstream_wire(&input.downstream_wire)?;
    validate_capability_overrides(&input.capability_overrides)?;
    if let Some(entries) = &input.extra_fields_whitelist {
        validate_extra_fields_whitelist(entries)
            .map_err(|e| format!("extra_fields_whitelist {e}"))?;
    }
    if let Some(v) = input.active_probe_interval_seconds_override
        && !(1..=i32::MAX as u64).contains(&v)
    {
        return Err(
            "active_probe_interval_seconds_override must be between 1 and 2147483647".to_string(),
        );
    }
    if let Some(v) = input.active_probe_success_threshold_override
        && !(1..=i32::MAX as u32).contains(&v)
    {
        return Err(
            "active_probe_success_threshold_override must be between 1 and 2147483647".to_string(),
        );
    }
    if let Some(v) = input.request_timeout_ms_override
        && !(1..=i32::MAX as u64).contains(&v)
    {
        return Err("request_timeout_ms_override must be between 1 and 2147483647".to_string());
    }
    if input.channel_retry_interval_ms < 0 {
        return Err("channel_retry_interval_ms must be >= 0".to_string());
    }

    Ok(())
}

pub(super) fn validate_update_provider_input(
    input: &UpdateMonoizeProviderInput,
) -> Result<(), String> {
    if let Some(channels) = &input.channels {
        validate_channels(channels, false)?;
    }
    if let Some(wire) = &input.downstream_wire {
        validate_downstream_wire(wire)?;
    }
    if let Some(overrides) = &input.capability_overrides {
        validate_capability_overrides(overrides)?;
    }
    if let Some(Some(entries)) = &input.extra_fields_whitelist {
        validate_extra_fields_whitelist(entries)
            .map_err(|e| format!("extra_fields_whitelist {e}"))?;
    }
    if let Some(Some(v)) = input.active_probe_interval_seconds_override
        && !(1..=i32::MAX as u64).contains(&v)
    {
        return Err(
            "active_probe_interval_seconds_override must be between 1 and 2147483647".to_string(),
        );
    }
    if let Some(Some(v)) = input.active_probe_success_threshold_override
        && !(1..=i32::MAX as u32).contains(&v)
    {
        return Err(
            "active_probe_success_threshold_override must be between 1 and 2147483647".to_string(),
        );
    }
    if let Some(Some(v)) = input.request_timeout_ms_override
        && !(1..=i32::MAX as u64).contains(&v)
    {
        return Err("request_timeout_ms_override must be between 1 and 2147483647".to_string());
    }
    if let Some(v) = input.channel_retry_interval_ms
        && v < 0
    {
        return Err("channel_retry_interval_ms must be >= 0".to_string());
    }

    Ok(())
}
