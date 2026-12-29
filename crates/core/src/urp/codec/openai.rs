//! Parts that Chat Completions and Responses share.

use super::failure::{BAD_GATEWAY, Reason};
use super::value::{
    Object, Put, boolean, exactly, filled, is_filled, members, number, string, token,
};
use crate::urp::{
    ApiError, CacheBreakpoint, CachePlacement, Effort, Layout, Losses, Owner, PersistentReasoning,
    PromptCache, Protocol, Reader, ReasoningConfig, ReasoningMode, Request, Slot, Tier,
    TokenLogprob, TokenScore,
};
use serde_json::{Map, Value, json};

const MARKER: &str = "prompt_cache_breakpoint";

/// Reads the explicit marker of a part. An `implicit` one marks nothing.
pub(super) fn cache_breakpoint(reader: &mut Reader) -> Option<CacheBreakpoint> {
    if reader.peek(MARKER)?.get("mode")? != "explicit" {
        return None;
    }
    reader.object(MARKER, |marker| {
        let _ = marker.take("mode", exactly("explicit"));
        CacheBreakpoint {
            ttl: marker.take("ttl", string),
            managed: false,
        }
    })
}

pub(super) fn write_cache_breakpoint(cache: &CacheBreakpoint, object: &mut Object) {
    let mut marker = Map::new();
    marker.put("mode", "explicit");
    marker.put_some("ttl", cache.ttl.as_deref());
    object.put(MARKER, marker);
}

/// Reads the members about the prompt cache.
pub(super) fn prompt_cache(reader: &mut Reader) -> PromptCache {
    let options = reader.group("prompt_cache_options", |options| {
        (
            options.take("mode", filled).map(CachePlacement::from),
            options.take("ttl", string),
        )
    });
    let (placement, ttl) = options.unwrap_or_default();
    PromptCache {
        placement,
        ttl,
        key: reader.take("prompt_cache_key", string),
        retention: reader.take("prompt_cache_retention", string),
        managed: false,
    }
}

/// Writes them. The mode of another protocol only applies when this model has explicit markers.
pub(super) fn write_prompt_cache(cache: PromptCache, keep_mode: bool, object: &mut Object) {
    let PromptCache {
        placement,
        ttl,
        key,
        retention,
        managed: _,
    } = cache;
    if keep_mode {
        let mut options = Map::new();
        options.put_some("mode", placement.as_ref().map(CachePlacement::as_str));
        options.put_some("ttl", ttl);
        if !options.is_empty() {
            object.put("prompt_cache_options", options);
        }
    }
    object.put_some("prompt_cache_key", key);
    object.put_some("prompt_cache_retention", retention);
}

/// Reads members that both protocols have at the top of a request.
pub(super) fn shared_controls(reader: &mut Reader, request: &mut Request) {
    request.stream = reader.take("stream", boolean);
    request.temperature = reader.take("temperature", number);
    request.top_p = reader.take("top_p", number);
    request.parallel_tool_calls = reader.take("parallel_tool_calls", boolean);
    request.history.store = reader.take("store", boolean);
    request.user = reader.take("user", string);
    request.safety_identifier = reader.take("safety_identifier", string);
    request.moderation = reader.take("moderation", super::value::object);
    request.metadata = reader.take("metadata", members).unwrap_or_default();
    request.cache = prompt_cache(reader);
}

pub(super) fn tier(origin: Protocol, reader: &mut Reader) -> Option<Tier> {
    reader.take_spelled("service_tier", |value| {
        token(value).map(|(name, spelling)| (Tier::read(origin, &name), spelling))
    })
}

pub(super) fn write_tier(
    target: Protocol,
    tier: Option<Tier>,
    layout: &Layout,
    object: &mut Object,
    losses: &mut Losses,
) {
    let Some(tier) = tier else { return };
    let native = layout.token("service_tier", |name| Tier::read(target, name) == tier);
    match native.or_else(|| tier.requested(target)) {
        Some(name) => object.put("service_tier", name),
        None => losses.add(Owner::Request, None, "service.tier"),
    }
}

/// Reads the `reasoning` object of Responses, which a config update repeats.
pub(super) fn reasoning_config(reader: &mut Reader) -> ReasoningConfig {
    let deadline = |config: &Value| is_filled(config.pointer("/persistent/deadline"));
    let persistent = if reader.peek("experimental").is_some_and(deadline) {
        reader
            .group("experimental", |experimental| {
                experimental.object("persistent", |persistent| {
                    persistent.take("deadline", filled)
                })
            })
            .flatten()
            .flatten()
    } else {
        None
    };
    ReasoningConfig {
        effort: reader.take("effort", filled).map(Effort::from),
        summary: reader.take("summary", filled),
        mode: reader.take("mode", filled).map(ReasoningMode::from),
        context: reader.take("context", filled),
        persistent: persistent.map(|deadline| PersistentReasoning::Hosted { deadline }),
        ..ReasoningConfig::default()
    }
}

/// Writes the members that [`reasoning_config`] reads. The caller handles all others.
pub(super) fn write_reasoning_config(config: &ReasoningConfig) -> Object {
    let mut object = Map::new();
    object.put_some("effort", config.effort.as_ref().map(Effort::as_str));
    object.put_some("summary", config.summary.as_deref());
    object.put_some("mode", config.mode.as_ref().map(ReasoningMode::as_str));
    object.put_some("context", config.context.as_deref());
    if let Some(PersistentReasoning::Hosted { deadline }) = &config.persistent {
        object.put(
            "experimental",
            json!({"persistent": {"deadline": deadline}}),
        );
    }
    object
}

fn score(value: Value) -> Result<(TokenScore, Reader), Value> {
    let readable = value.get("token").is_some_and(Value::is_string)
        && value.get("logprob").is_some_and(Value::is_number);
    let mut reader = match value {
        Value::Object(object) if readable => Reader::new(object),
        other => return Err(other),
    };
    let score = TokenScore {
        token: reader.take("token", string).unwrap_or_default(),
        token_id: None,
        bytes: reader.take("bytes", |value| {
            serde_json::from_value(value.clone()).map_err(|_| value)
        }),
        logprob: reader.take("logprob", number).unwrap_or_else(|| 0.into()),
    };
    Ok((score, reader))
}

/// Reads the list `key` of token scores.
pub(super) fn logprobs(reader: &mut Reader, key: &str) -> Vec<TokenLogprob> {
    let is_empty = |value: &Value| value.as_array().is_none_or(Vec::is_empty);
    if reader.peek(key).is_none_or(is_empty) {
        return Vec::new();
    }
    let scores = reader.list(key, |value| {
        let (chosen, mut reader) = score(value)?;
        let top = if reader.peek("top_logprobs").is_none_or(is_empty) {
            None
        } else {
            reader.list("top_logprobs", |value| {
                score(value).map(|(score, reader)| (score, Slot::Object(reader.finish())))
            })
        };
        let top = top.unwrap_or_default();
        Ok((TokenLogprob { chosen, top }, Slot::Object(reader.finish())))
    });
    scores.unwrap_or_default()
}

fn write_score(score: TokenScore) -> Object {
    let TokenScore {
        token,
        token_id: _,
        bytes,
        logprob,
    } = score;
    let mut object = Map::new();
    object.put("token", token);
    object.put("logprob", Value::Number(logprob));
    object.put_some("bytes", bytes);
    object
}

pub(super) fn write_logprobs(logprobs: Vec<TokenLogprob>) -> Vec<Value> {
    let write = |TokenLogprob { chosen, top }| {
        let mut object = write_score(chosen);
        if !top.is_empty() {
            let top = top
                .into_iter()
                .map(|score| Value::Object(write_score(score)));
            object.put("top_logprobs", top.collect::<Vec<_>>());
        }
        Value::Object(object)
    };
    logprobs.into_iter().map(write).collect()
}

/// Reads an error object. Its `code` can be a number. Headers are up to the caller, because only
/// Responses has them, and not only here.
pub(super) fn error(origin: Protocol, mut reader: Reader) -> ApiError {
    let mut status = None;
    let code = reader.take("code", |value| match value {
        Value::Number(number) => {
            status = number.as_u64().and_then(|code| u16::try_from(code).ok());
            match status {
                Some(_) => Ok(None),
                None => Err(Value::Number(number)),
            }
        }
        other => filled(other).map(Some),
    });
    ApiError {
        status: status.filter(|status| (400..600).contains(status)),
        class: reader.take("type", filled),
        code: code.flatten(),
        message: reader.take("message", string),
        param: reader.take("param", string),
        headers: Map::new(),
        native: Some(crate::urp::Native::new(origin, reader.finish())),
        body: None,
    }
}

/// Classes of other protocols, with the names that OpenAI uses.
const CLASSES: [(&[&str], &str); 6] = [
    (
        &["INVALID_ARGUMENT", "FAILED_PRECONDITION", "OUT_OF_RANGE"],
        "invalid_request_error",
    ),
    (&["UNAUTHENTICATED"], "authentication_error"),
    (&["PERMISSION_DENIED"], "permission_error"),
    (&["NOT_FOUND"], "not_found_error"),
    (&["RESOURCE_EXHAUSTED"], "rate_limit_error"),
    (
        &[
            "overloaded_error",
            "api_error",
            "timeout_error",
            "INTERNAL",
            "UNAVAILABLE",
            "DEADLINE_EXCEEDED",
        ],
        "server_error",
    ),
];

/// Writes the error object of a failure that another protocol or the gateway reports, and its HTTP
/// status.
pub(super) fn write_error(error: ApiError) -> (u16, Object) {
    let reason = Reason::of(&error);
    let ApiError {
        status,
        class,
        code,
        message,
        param,
        headers: _,
        native: _,
        body: _,
    } = error;
    let known = class.as_deref().and_then(|class| {
        CLASSES
            .iter()
            .find_map(|(names, name)| names.contains(&class).then_some(*name))
    });
    let (status, class, code) = match reason {
        Some(Reason::TooLong) => (
            400,
            "invalid_request_error".to_owned(),
            Some("context_length_exceeded".to_owned()),
        ),
        Some(Reason::Quota) => (
            429,
            "insufficient_quota".to_owned(),
            Some("project_spend_limit_exceeded".to_owned()),
        ),
        Some(Reason::RateLimit) => (
            429,
            "rate_limit_error".to_owned(),
            code.or_else(|| Some("rate_limit_exceeded".to_owned())),
        ),
        Some(Reason::Overload) => (
            503,
            "service_unavailable_error".to_owned(),
            Some("server_is_overloaded".to_owned()),
        ),
        None => {
            let class = known.map(str::to_owned).or(class);
            let class = class.unwrap_or_else(|| class_of(status).to_owned());
            (status.unwrap_or(BAD_GATEWAY), class, code)
        }
    };
    let mut object = Map::new();
    object.put("message", message.unwrap_or_default());
    object.put("type", class);
    object.put("param", param);
    object.put("code", code);
    (status, object)
}

fn class_of(status: Option<u16>) -> &'static str {
    match status {
        Some(401) => "authentication_error",
        Some(403) => "permission_error",
        Some(404) => "not_found_error",
        Some(429) => "rate_limit_error",
        Some(400..500) => "invalid_request_error",
        _ => "server_error",
    }
}
