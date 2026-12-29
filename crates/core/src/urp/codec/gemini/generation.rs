//! The generation config: sampling, thinking, and the form of the answer.

use super::names::ProtoNames;
use super::{image, unsupported};
use crate::urp::{
    AudioOutput, Effort, ImageGenerationOptions, Layout, LogprobConfig, Losses, Modality, Owner,
    Reader, ReasoningConfig, ReasoningMode, Request, ResponseFormat, Schema, SchemaDialect, Slot,
    Unsupported,
    capabilities::{DisabledThinkingWire, ReasoningStyle},
    codec::Upstream,
    codec::effort::{budget_of, effort_for, supported},
    codec::schema::json_schema as as_json_schema,
    codec::value::{
        Object, Parsed, Put, boolean, is_filled, json_schema, number, object, signed, small,
        strings, token, unsigned,
    },
};
use serde_json::{Map, Number, Value};

pub(super) fn read(reader: &mut Reader, request: &mut Request) {
    reader.group(&reader.name("generationConfig"), |config| {
        request.max_output_tokens = config.take(&config.name("maxOutputTokens"), unsigned);
        request.temperature = config.take("temperature", number);
        request.top_p = config.take(&config.name("topP"), number);
        request.top_k = config.take(&config.name("topK"), number);
        request.seed = config.take("seed", signed);
        request.presence_penalty = config.take(&config.name("presencePenalty"), number);
        request.frequency_penalty = config.take(&config.name("frequencyPenalty"), number);
        request.candidates = config.take(&config.name("candidateCount"), small);
        request.stop = config
            .take(&config.name("stopSequences"), string_list)
            .unwrap_or_default();
        request.logprobs = logprobs(config);
        request.reasoning = config.object(&config.name("thinkingConfig"), thinking);
        request.output_modalities = modalities(config);
        request.image_generation = image::read_config(config);
        request.response_format = mime_and_schema(config);
        config.group(&config.name("responseFormat"), |format| {
            image::read_format(format, &mut request.image_generation);
            request.audio = audio(format);
            if request.response_format.is_none() {
                request.response_format = text_format(format);
            }
        });
    });
}

fn string_list(value: Value) -> Parsed<Vec<String>> {
    match value.is_array() {
        true => strings(value).map(|(list, _)| list),
        false => Err(value),
    }
}

fn logprobs(config: &mut Reader) -> Option<LogprobConfig> {
    let enabled = config.take(&config.name("responseLogprobs"), boolean);
    let top = config.take("logprobs", small);
    (enabled.is_some() || top.is_some()).then_some(LogprobConfig { enabled, top })
}

/// A budget of -1 leaves the amount to the model.
fn thinking(config: &mut Reader) -> ReasoningConfig {
    let budget = config.name("thinkingBudget");
    let dynamic = config.take(&budget, |value| match value.as_i64() {
        Some(-1) => Ok(ReasoningMode::Adaptive),
        _ => Err(value),
    });
    ReasoningConfig {
        effort: config.take_spelled(&config.name("thinkingLevel"), |value| {
            if value == "THINKING_LEVEL_UNSPECIFIED" {
                return Err(value);
            }
            token(value).map(|(level, spelling)| (effort(&level), spelling))
        }),
        mode: dynamic,
        budget_tokens: config.take(&budget, unsigned),
        returned: config.take(&config.name("includeThoughts"), boolean),
        ..ReasoningConfig::default()
    }
}

fn effort(level: &str) -> Effort {
    Effort::from(level.to_ascii_lowercase())
}

fn modality(name: &str) -> Modality {
    Modality::from(name.to_ascii_lowercase())
}

fn modalities(config: &mut Reader) -> Vec<Modality> {
    let key = config.name("responseModalities");
    let named =
        |list: &Vec<Value>| !list.is_empty() && list.iter().all(|name| is_filled(Some(name)));
    if !config
        .peek(&key)
        .and_then(Value::as_array)
        .is_some_and(named)
    {
        return Vec::new();
    }
    let modalities = config.list(&key, |value| {
        token(value).map(|(name, spelling)| (modality(&name), Slot::Typed(spelling)))
    });
    modalities.unwrap_or_default()
}

/// Audio formats and their names here.
const AUDIO: [(&str, &str); 4] = [
    ("wav", "AUDIO_WAV"),
    ("mp3", "AUDIO_MP3"),
    ("pcm16", "AUDIO_L16"),
    ("opus", "AUDIO_OGG_OPUS"),
];

fn audio(format: &mut Reader) -> Option<AudioOutput> {
    let native = format
        .peek("audio")
        .and_then(|audio| audio.get("mimeType"))?;
    let (name, _) = AUDIO.iter().find(|(_, known)| native == known)?;
    format.object("audio", |audio| {
        let _ = audio.take("mimeType", |_| Ok(()));
        AudioOutput {
            format: Some((*name).to_owned()),
            voice: None,
        }
    })
}

/// What a MIME type asks for, in the spelling of either format object.
fn answer_kind(mime: &str) -> Option<AnswerKind> {
    Some(match mime {
        "text/plain" | "TEXT_PLAIN" => AnswerKind::Text,
        // One of the values of an enum schema, without the quotes of a JSON string.
        "application/json" | "APPLICATION_JSON" | "text/x.enum" => AnswerKind::Json,
        _ => return None,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AnswerKind {
    Text,
    Json,
}

/// Reads the MIME type under `key`, and the schema that `take_schema` finds next to it.
fn answer(
    reader: &mut Reader,
    key: &str,
    take_schema: impl FnOnce(&mut Reader) -> Option<Schema>,
) -> Option<ResponseFormat> {
    let kind = answer_kind(reader.peek(key)?.as_str()?)?;
    let _ = reader.take_spelled(key, token);
    Some(match kind {
        AnswerKind::Text => ResponseFormat::Text,
        AnswerKind::Json => match take_schema(reader) {
            Some(schema) => ResponseFormat::JsonSchema {
                name: None,
                description: None,
                schema,
                strict: None,
            },
            None => ResponseFormat::JsonObject,
        },
    })
}

fn mime_and_schema(config: &mut Reader) -> Option<ResponseFormat> {
    let key = config.name("responseMimeType");
    answer(config, &key, |config| {
        let schema = config.take(&config.name("responseJsonSchema"), json_schema);
        schema.or_else(|| config.take(&config.name("responseSchema"), open_api))
    })
}

fn text_format(format: &mut Reader) -> Option<ResponseFormat> {
    let mime = format.peek("text")?.get("mimeType")?.as_str()?;
    answer_kind(mime)?;
    format
        .object("text", |text| {
            answer(text, "mimeType", |text| text.take("schema", json_schema))
        })
        .flatten()
}

pub(super) fn open_api(value: Value) -> Parsed<Schema> {
    object(value).map(|value| Schema {
        dialect: SchemaDialect::OpenApi,
        value,
    })
}

/// The parts of a request that belong into the generation config.
pub(super) struct Generation {
    pub max_output_tokens: Option<u64>,
    pub temperature: Option<Number>,
    pub top_p: Option<Number>,
    pub top_k: Option<Number>,
    pub seed: Option<i64>,
    pub presence_penalty: Option<Number>,
    pub frequency_penalty: Option<Number>,
    pub candidates: Option<u32>,
    pub stop: Vec<String>,
    pub logprobs: Option<LogprobConfig>,
    pub reasoning: Option<ReasoningConfig>,
    pub output_modalities: Vec<Modality>,
    pub image: Option<ImageGenerationOptions>,
    pub audio: Option<AudioOutput>,
    pub response_format: Option<ResponseFormat>,
}

/// `layout` is how the request wrote its generation config, and empty for another protocol.
pub(super) fn write(
    generation: Generation,
    layout: &Layout,
    native: bool,
    upstream: &Upstream<'_>,
    losses: &mut Losses,
) -> Result<Object, Unsupported> {
    let Generation {
        max_output_tokens,
        temperature,
        top_p,
        top_k,
        seed,
        presence_penalty,
        frequency_penalty,
        candidates,
        stop,
        logprobs,
        reasoning,
        mut output_modalities,
        image,
        audio,
        response_format,
    } = generation;
    let mut config = Map::new();
    config.put_some("maxOutputTokens", max_output_tokens);
    config.put_some("temperature", temperature.map(Value::Number));
    config.put_some("topP", top_p.map(Value::Number));
    config.put_some("topK", top_k.map(Value::Number));
    config.put_some("seed", seed);
    config.put_some("presencePenalty", presence_penalty.map(Value::Number));
    config.put_some("frequencyPenalty", frequency_penalty.map(Value::Number));
    config.put_some("candidateCount", candidates);
    if !stop.is_empty() {
        config.put("stopSequences", stop);
    }
    if let Some(LogprobConfig { enabled, top }) = logprobs {
        // The provider accepts a number of alternatives only together with the switch.
        let implied = top.map(|_| true).filter(|_| !native);
        config.put_some("responseLogprobs", enabled.or(implied));
        config.put_some("logprobs", top.filter(|_| native || enabled != Some(false)));
    }
    if let Some(reasoning) = reasoning {
        let written = match native {
            true => native_thinking(reasoning, layout),
            false => thinking_for(reasoning, upstream, losses)?,
        };
        if native || !written.is_empty() {
            config.put("thinkingConfig", written);
        }
    }

    let mut format = Map::new();
    if let Some(image) = image {
        if !native && output_modalities.is_empty() {
            output_modalities = vec![Modality::Text, Modality::Image];
        }
        let places = (&mut config, &mut format);
        image::write(image, upstream.capabilities, layout, places, losses);
    }
    write_audio(audio, &mut format, losses);
    if let Some(response_format) = response_format {
        write_format(response_format, layout, &mut config, &mut format, losses);
    }
    if !format.is_empty() {
        config.put("responseFormat", format);
    }
    if !output_modalities.is_empty() {
        config.put(
            "responseModalities",
            write_modalities(&output_modalities, layout),
        );
    }
    Ok(config)
}

fn write_modalities(modalities: &[Modality], layout: &Layout) -> Vec<String> {
    let native: Vec<&str> = layout.tokens(&layout.name("responseModalities")).collect();
    let write = |typed: &Modality| {
        let known = native.iter().find(|name| modality(name) == *typed);
        known.map_or_else(
            || typed.as_str().to_ascii_uppercase(),
            |name| (*name).to_owned(),
        )
    };
    modalities.iter().map(write).collect()
}

fn write_audio(audio: Option<AudioOutput>, format: &mut Object, losses: &mut Losses) {
    let Some(AudioOutput {
        format: name,
        voice,
    }) = audio
    else {
        return;
    };
    if voice.is_some() {
        // Every provider has voices of its own.
        losses.add(Owner::Request, None, "audio.voice");
    }
    let Some(name) = name else { return };
    match AUDIO.iter().find(|(known, _)| *known == name) {
        Some((_, native)) => {
            let mut audio = Map::new();
            audio.put("mimeType", *native);
            format.put("audio", audio);
        }
        None => losses.add(Owner::Request, None, "audio.format"),
    }
}

fn write_format(
    format: ResponseFormat,
    layout: &Layout,
    config: &mut Object,
    formats: &mut Object,
    losses: &mut Losses,
) {
    let (kind, schema) = match format {
        ResponseFormat::Text => (AnswerKind::Text, None),
        ResponseFormat::JsonObject => (AnswerKind::Json, None),
        ResponseFormat::JsonSchema {
            // Only labels the schema.
            name: _,
            description,
            schema,
            // The provider holds every answer to its schema.
            strict: _,
        } => {
            if description.is_some() {
                losses.add(Owner::Request, None, "response_format.description");
            }
            (AnswerKind::Json, Some(schema))
        }
    };
    let text = layout
        .nested(&layout.name("responseFormat"))
        .and_then(|formats| formats.nested("text"));
    if text.is_some_and(|text| text.is_typed("mimeType")) {
        let mut text = Map::new();
        text.put(
            "mimeType",
            match kind {
                AnswerKind::Text => "TEXT_PLAIN",
                AnswerKind::Json => "APPLICATION_JSON",
            },
        );
        text.put_some("schema", schema.map(as_json_schema));
        formats.put("text", text);
        return;
    }
    let mime = layout.token(&layout.name("responseMimeType"), |mime| {
        answer_kind(mime) == Some(kind)
    });
    config.put(
        "responseMimeType",
        mime.unwrap_or(match kind {
            AnswerKind::Text => "text/plain",
            AnswerKind::Json => "application/json",
        }),
    );
    if let Some(Schema { dialect, value }) = schema {
        let key = match dialect {
            SchemaDialect::JsonSchema => "responseJsonSchema",
            SchemaDialect::OpenApi => "responseSchema",
        };
        config.put(key, value);
    }
}

fn level(effort: &Effort) -> String {
    effort.as_str().to_ascii_uppercase()
}

/// Writes the controls of a client of this protocol, also when they contradict each other.
fn native_thinking(reasoning: ReasoningConfig, layout: &Layout) -> Object {
    let budget = match reasoning.mode {
        Some(ReasoningMode::Disabled) => Some(Value::from(0)),
        Some(ReasoningMode::Adaptive | ReasoningMode::Enabled) => Some(Value::from(-1)),
        _ => reasoning.budget_tokens.map(Value::from),
    };
    let layout = layout.nested(&layout.name("thinkingConfig"));
    let mut thinking = Map::new();
    if let Some(typed) = &reasoning.effort {
        let native = layout.and_then(|layout| {
            layout.token(&layout.name("thinkingLevel"), |name| effort(name) == *typed)
        });
        thinking.put(
            "thinkingLevel",
            native.map_or_else(|| level(typed), str::to_owned),
        );
    }
    thinking.put_some("thinkingBudget", budget);
    thinking.put_some("includeThoughts", reasoning.returned);
    thinking
}

/// Translates the controls of another protocol. The provider rejects a level next to a budget.
fn thinking_for(
    reasoning: ReasoningConfig,
    upstream: &Upstream<'_>,
    losses: &mut Losses,
) -> Result<Object, Unsupported> {
    let disabled = reasoning.is_disabled()
        || reasoning.effort == Some(Effort::None)
        || reasoning.budget_tokens == Some(0);
    let ReasoningConfig {
        effort,
        mode,
        budget_tokens,
        summary,
        display,
        returned,
        // The provider always returns its state.
        encrypted: _,
        context,
        persistent,
    } = reasoning;
    if persistent.is_some() {
        return Err(unsupported("persistent reasoning"));
    }
    if context.is_some() {
        losses.add(Owner::Request, None, "reasoning.context");
    }
    let caps = upstream.capabilities;
    let mut thinking = Map::new();
    if caps.reasoning_style == ReasoningStyle::Unsupported {
        losses.add(Owner::Request, None, "reasoning");
        return Ok(thinking);
    }
    let dynamic = matches!(mode, Some(ReasoningMode::Adaptive | ReasoningMode::Enabled));
    let asks = dynamic || effort.is_some() || budget_tokens.is_some();
    let tiers = caps.effort_budgets.as_ref().unwrap_or(upstream.budgets);
    let levels = &caps.supported_efforts;
    if disabled {
        if caps.disabled_thinking_wire != DisabledThinkingWire::Omit {
            let mandatory =
                caps.reasoning_style == ReasoningStyle::Budget && !caps.budget_can_disable;
            let budget = if mandatory {
                caps.budget_min.unwrap_or(0)
            } else {
                0
            };
            thinking.put("thinkingBudget", budget);
        }
    } else if caps.reasoning_style == ReasoningStyle::Budget {
        let budget = budget_tokens.or_else(|| budget_of(effort.as_ref()?, tiers));
        let budget = budget.map(|budget| {
            let budget = budget.max(caps.budget_min.unwrap_or(0));
            Value::from(budget.min(caps.budget_max.unwrap_or(budget)))
        });
        thinking.put_some("thinkingBudget", budget.or(dynamic.then(|| (-1).into())));
    } else if caps.has_effort_rule() && !levels.is_empty() {
        let requested = effort.or_else(|| budget_tokens.map(|n| effort_for(n, tiers)));
        if let Some(requested) = requested {
            thinking.put("thinkingLevel", level(&supported(requested, levels)));
        }
    } else if let Some(effort) = &effort {
        thinking.put("thinkingLevel", level(effort));
        if budget_tokens.is_some() {
            losses.add(Owner::Request, None, "reasoning.budget_tokens");
        }
    } else {
        let budget = budget_tokens.map(Value::from);
        thinking.put_some("thinkingBudget", budget.or(dynamic.then(|| (-1).into())));
    }
    // More computation does not ask for visible thoughts.
    if returned.is_some() || summary.is_some() || display.is_some() || (asks && !disabled) {
        let summarized = summary.is_some_and(|summary| summary != "none")
            || matches!(display.as_deref(), Some("summarized" | "updates"));
        let shown =
            !disabled && returned.unwrap_or(summarized) && display.as_deref() != Some("omitted");
        thinking.put("includeThoughts", shown);
    }
    Ok(thinking)
}
