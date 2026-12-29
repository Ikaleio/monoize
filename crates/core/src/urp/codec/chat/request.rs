//! Reads a request.

use super::{ORIGIN, controls, conversation, tools};
use crate::urp::{
    AudioOutput, CachePlacement, Fallback, FallbackModel, ImageGenerationOptions, LogprobConfig,
    Modality, Native, Reader, Request, ResponseFormat, Slot, Spelling,
    codec::openai::{shared_controls, tier},
    codec::value::{
        boolean, exactly, filled, json_schema, number, signed, small, string, strings, token,
        unsigned,
    },
    codec::{Malformed, cache_control},
};
use serde_json::Value;

/// The names of the output limit. The first one also covers the reasoning.
pub(super) const LIMITS: [&str; 2] = ["max_completion_tokens", "max_tokens"];

/// The names of the seed. Mistral has its own.
pub(super) const SEEDS: [&str; 2] = ["seed", "random_seed"];
/// The names of the end user. DeepSeek and GLM have their own.
pub(super) const USERS: [&str; 2] = ["user", "user_id"];

/// The member for the options of the Vercel gateway.
pub(super) const OPTIONS: &str = "providerOptions";

pub fn decode_request(body: Value) -> Result<Request, Malformed> {
    let Value::Object(body) = body else {
        return Err(Malformed::new("chat completion request must be object"));
    };
    let mut reader = Reader::new(body);
    let model = reader
        .take("model", filled)
        .ok_or_else(|| Malformed::new("missing model"))?;
    let mut request = Request {
        model,
        input: conversation::read(&mut reader)?,
        ..Request::default()
    };
    shared_controls(&mut reader, &mut request);
    request.stream_usage = reader
        .group("stream_options", |options| {
            options.take("include_usage", boolean)
        })
        .flatten();
    request.candidates = reader.take("n", small);
    request.max_output_tokens = LIMITS
        .into_iter()
        .find_map(|key| reader.take(key, unsigned));
    request.top_k = reader.take("top_k", number);
    request.seed = SEEDS.into_iter().find_map(|key| reader.take(key, signed));
    request.user = request
        .user
        .take()
        .or_else(|| reader.take(USERS[1], string));
    request.presence_penalty = reader.take("presence_penalty", number);
    request.frequency_penalty = reader.take("frequency_penalty", number);
    request.stop = reader.take_spelled("stop", strings).unwrap_or_default();
    request.logprobs = logprobs(&mut reader);
    request.reasoning = controls::read(&mut reader);
    request.verbosity = reader.take("verbosity", filled);
    request.response_format = response_format(&mut reader);
    request.output_modalities = modalities(&mut reader);
    request.image_generation = image_options(&mut reader);
    request.audio = audio(&mut reader);
    request.tools = tools::list(&mut reader);
    request.tools.extend(tools::search_tool(&mut reader));
    request.tool_choice = tools::read_choice(&mut reader);
    request.service.tier = tier(ORIGIN, &mut reader);
    request.session = reader.take("session_id", filled);
    request.fallback = fallback(&mut reader);
    if request.cache.placement.is_none()
        && request.cache.ttl.is_none()
        && let Some(marker) = cache_control(&mut reader)
    {
        request.cache.placement = Some(CachePlacement::Implicit);
        request.cache.ttl = marker.ttl;
    }
    request.native = Some(Native::new(ORIGIN, reader.finish()));
    Ok(request)
}

fn logprobs(reader: &mut Reader) -> Option<LogprobConfig> {
    let config = LogprobConfig {
        enabled: reader.take("logprobs", boolean),
        top: reader.take("top_logprobs", small),
    };
    (config.enabled.is_some() || config.top.is_some()).then_some(config)
}

fn response_format(reader: &mut Reader) -> Option<ResponseFormat> {
    let format = reader.peek("response_format")?;
    let kind = format.get("type")?.as_str()?.to_owned();
    let schema = format.pointer("/json_schema/schema");
    let known = match kind.as_str() {
        "text" | "json_object" => true,
        "json_schema" => schema.is_some_and(Value::is_object),
        _ => false,
    };
    if !known {
        return None;
    }
    reader
        .object("response_format", |format| {
            let _ = format.take("type", exactly(&kind));
            match kind.as_str() {
                "text" => Some(ResponseFormat::Text),
                "json_object" => Some(ResponseFormat::JsonObject),
                _ => format
                    .object("json_schema", |inner| {
                        Some(ResponseFormat::JsonSchema {
                            name: inner.take("name", string),
                            description: inner.take("description", string),
                            schema: inner.take("schema", json_schema)?,
                            strict: inner.take("strict", boolean),
                        })
                    })
                    .flatten(),
            }
        })
        .flatten()
}

fn modalities(reader: &mut Reader) -> Vec<Modality> {
    let list = |value: Value| match strings(value)? {
        (names, Spelling::List) => Ok(names),
        (names, _) => Err(Value::from(names.concat())),
    };
    let names = reader.take("modalities", list).unwrap_or_default();
    names.into_iter().map(Modality::from).collect()
}

fn image_options(reader: &mut Reader) -> Option<ImageGenerationOptions> {
    reader.object("image_config", |config| ImageGenerationOptions {
        aspect_ratio: config.take("aspect_ratio", string),
        resolution: config.take("image_size", string),
        ..ImageGenerationOptions::default()
    })
}

fn audio(reader: &mut Reader) -> Option<AudioOutput> {
    reader.object("audio", |audio| AudioOutput {
        format: audio.take("format", filled),
        voice: audio.take("voice", filled),
    })
}

/// Reads the models that may answer instead. The gateway of Vercel also takes them in its options.
fn fallback(reader: &mut Reader) -> Option<Fallback> {
    let nested = |reader: &mut Reader| {
        let models = reader.group(OPTIONS, |options| options.group("gateway", models));
        models.flatten().flatten()
    };
    models(reader)
        .or_else(|| nested(reader))
        .map(Fallback::Models)
}

fn models(reader: &mut Reader) -> Option<Vec<FallbackModel>> {
    let named = |models: &Value| {
        let models = models.as_array();
        models.is_some_and(|models| !models.is_empty() && models.iter().all(Value::is_string))
    };
    if !reader.peek("models").is_some_and(named) {
        return None;
    }
    reader.list("models", |value| {
        let (model, spelling) = token(value)?;
        let model = FallbackModel {
            model,
            native: None,
        };
        Ok((model, Slot::Typed(spelling)))
    })
}
