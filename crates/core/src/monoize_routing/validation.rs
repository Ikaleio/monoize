use super::types::*;
use crate::transforms::legacy::validate_capability_overrides;
use crate::upstream::{
    client_header_parts, compile_passthrough_regex, is_auth_header, passthrough_pattern,
};
use crate::urp::ChatDialect;
use std::collections::{BTreeMap, HashSet};

/// CP-INV-15: reserved header names that must not be overridden by Channel extras.
const EXTRA_HEADERS_RESERVED: &[&str] = &[
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "upgrade",
    "expect",
    "te",
    "trailer",
];

const EXTRA_HEADERS_MAX_ENTRIES: usize = 32;
const EXTRA_HEADERS_MAX_KEY_LEN: usize = 128;
const EXTRA_HEADERS_MAX_VALUE_LEN: usize = 4096;

fn validate_header_template(value: &str) -> Result<(), &'static str> {
    for (start, prefix) in value.match_indices("{client_header:") {
        let (name, _, _) = client_header_parts(&value[start + prefix.len()..])
            .ok_or("contains an unterminated client_header placeholder")?;
        let name = axum::http::HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| "requires a non-empty, valid client_header name")?;
        if is_auth_header(name.as_str())
            || name == "cookie"
            || name.as_str().starts_with("x-monoize-")
        {
            return Err("must not read credentials or cookies via client_header");
        }
    }
    Ok(())
}

fn validate_passthrough_pattern(pattern: &str) -> Result<(), &'static str> {
    if pattern.is_empty() {
        return Err("requires a non-empty passthrough regex");
    }
    compile_passthrough_regex(pattern)
        .map(|_| ())
        .map_err(|_| "contains an invalid passthrough regex")
}

pub fn validate_channel_extra_headers(
    channel_name: &str,
    headers: &BTreeMap<String, String>,
) -> Result<(), String> {
    if headers.len() > EXTRA_HEADERS_MAX_ENTRIES {
        return Err(format!(
            "channel '{channel_name}' extra_headers must contain at most {EXTRA_HEADERS_MAX_ENTRIES} entries"
        ));
    }
    let mut seen_lower = HashSet::new();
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
        if let Some(pattern) = passthrough_pattern(trimmed) {
            validate_passthrough_pattern(pattern).map_err(|reason| {
                format!("channel '{channel_name}' extra_headers key '{trimmed}' {reason}")
            })?;
            continue;
        }
        let name = axum::http::HeaderName::from_bytes(trimmed.as_bytes()).map_err(|_| {
            format!(
                "channel '{channel_name}' extra_headers key '{trimmed}' contains invalid characters"
            )
        })?;
        if EXTRA_HEADERS_RESERVED.contains(&name.as_str()) {
            return Err(format!(
                "channel '{channel_name}' extra_headers key '{trimmed}' is reserved and must not be set"
            ));
        }
        if !seen_lower.insert(name) {
            return Err(format!(
                "channel '{channel_name}' extra_headers contains duplicate key '{trimmed}'"
            ));
        }
        if trimmed != "*" {
            if !value
                .bytes()
                .all(|b| b == b'\t' || (0x20..=0x7e).contains(&b))
            {
                return Err(format!(
                    "channel '{channel_name}' extra_headers value for '{trimmed}' contains invalid HTTP header characters"
                ));
            }
            validate_header_template(value).map_err(|reason| {
                format!("channel '{channel_name}' extra_headers value for '{trimmed}' {reason}")
            })?;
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

pub fn validate_channel_options(
    channel_index: usize,
    channel: &CreateMonoizeChannelInput,
) -> Result<(), (String, &'static str)> {
    validate_channel_policies(
        channel_index,
        channel.provider_type,
        channel.responses.flatten(),
        channel.model_overrides.as_deref().unwrap_or_default(),
    )
}

pub fn validate_channel_policies(
    channel_index: usize,
    provider_type: MonoizeProviderType,
    responses: Option<ResponsesOptions>,
    overrides: &[ChannelModelOverride],
) -> Result<(), (String, &'static str)> {
    if let Some(options) = responses {
        validate_responses_options(Some(provider_type), options)
            .map_err(|(field, message)| (format!("channels[{channel_index}].{field}"), message))?;
    }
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
    validate_channel_set(
        !channels.is_empty(),
        channels.iter().any(|c| !c.models.is_empty()),
    )?;
    validate_channel_inputs(channels, require_api_key)
}

pub fn validate_channel_set(has_channels: bool, has_models: bool) -> Result<(), String> {
    if !has_channels {
        return Err("channels must not be empty".to_string());
    }
    if !has_models {
        return Err("at least one channel must define a model".to_string());
    }
    Ok(())
}

pub fn validate_channel_inputs(
    channels: &[CreateMonoizeChannelInput],
    require_api_key: bool,
) -> Result<(), String> {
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

pub fn validate_forwarding(forwarding: &Forwarding) -> Result<(), String> {
    if let Some(index) = forwarding
        .allowed
        .iter()
        .position(|name| name.contains('.'))
    {
        return Err(format!(
            "forwarding.allowed[{index}] must be a top-level field such as 'provider', which includes all of its fields"
        ));
    }
    for (list, paths) in [
        ("allowed", &forwarding.allowed),
        ("blocked", &forwarding.blocked),
    ] {
        let invalid = |path: &String| {
            path.contains(['*', '?'])
                || path
                    .split('.')
                    .any(|segment| segment.is_empty() || segment.trim() != segment)
        };
        if let Some(index) = paths.iter().position(invalid) {
            return Err(format!(
                "forwarding.{list}[{index}] must be a field name such as 'provider', without wildcards or spaces around a name"
            ));
        }
    }
    Ok(())
}

pub fn validate_create_provider_input(input: &CreateMonoizeProviderInput) -> Result<(), String> {
    if input.name.trim().is_empty() {
        return Err("provider name must not be empty".to_string());
    }
    validate_channels(&input.channels, true)?;
    validate_capability_overrides(&input.capability_overrides)?;
    validate_forwarding(&input.forwarding)?;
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

pub fn validate_update_provider_input(input: &UpdateMonoizeProviderInput) -> Result<(), String> {
    if let Some(channels) = &input.channels {
        validate_channels(channels, false)?;
    }
    if let Some(overrides) = &input.capability_overrides {
        validate_capability_overrides(overrides)?;
    }
    if let Some(forwarding) = &input.forwarding {
        validate_forwarding(forwarding)?;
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

#[cfg(test)]
mod header_validation_tests {
    use super::*;

    #[test]
    fn credentials_can_be_set_but_not_read_from_client_templates() {
        let mut headers = BTreeMap::from([
            ("Authorization".into(), "Bearer {api_key}".into()),
            ("*".into(), String::new()),
            ("ReGeX:^x-.*$".into(), "true".into()),
            (
                "X-Session".into(),
                "{client_header:X-Session|{request_id}}".into(),
            ),
        ]);
        validate_channel_extra_headers("test", &headers).unwrap();
        for invalid in [
            "{client_header:ok} {client_header:AuThoRization}",
            "{client_header: X-API-Key |missing}",
            "{client_header:cookie}",
            "{client_header:proxy-authorization}",
            "{client_header:x-goog-api-key}",
            "{client_header:api-key}",
            "{client_header:x-monoize-internal}",
            "{client_header:|{api_key}}",
            "{client_header:unclosed|{model}",
            "non-ascii-\u{00e9}",
        ] {
            headers.insert("X-Session".into(), invalid.into());
            assert!(validate_channel_extra_headers("test", &headers).is_err());
        }
    }

    #[test]
    fn rejects_bad_rules_and_ambiguous_headers() {
        for key in [
            "re:",
            "Regex:[",
            "X:invalid",
            "Connection",
            "HoSt",
            "x-test",
        ] {
            let headers = BTreeMap::from([("X-Test".into(), "a".into()), (key.into(), "b".into())]);
            assert!(validate_channel_extra_headers("test", &headers).is_err());
        }
    }
}
