//! `generationConfig` encoding (PG4c, PG4i, GEM-4, GEM-4a): native passthrough members with
//! every typed control overlaid. A typed value, including its absence, wins over a retained
//! native member.

use super::object_member;
use crate::urp::capabilities::ReasoningStyle;
use crate::urp::compat::tools::{GeminiToolMapping, gemini_tool_mapping};
use crate::urp::decode::gemini::{
    RESPONSE_SCHEMA_KEYS, TYPED_GENERATION_KEYS, TYPED_THINKING_KEYS, is_typed_response_mime,
    native_schema_types, strip_text_response_format,
};
use crate::urp::encode::EncodeContext;
use crate::urp::reasoning::{budget_to_effort, effort_to_budget};
use crate::urp::{
    CHAT_REASONING_CONFIG_EXTRA_KEY, GEMINI_ENUM_FORMAT_KEY, GEMINI_TEXT_FORMAT_KEY,
    ReasoningConfig, ReasoningDisplay, ReasoningEffort, ReasoningMode, ReasoningSummaryMode,
    ResponseFormat, StopControl, UrpRequest,
};
use serde_json::{Map, Value, json};
use std::cmp::Reverse;

pub(super) fn generation_config(req: &UrpRequest, ctx: &EncodeContext<'_>) -> Map<String, Value> {
    let mut config = req
        .extra_body
        .get("generationConfig")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for key in TYPED_GENERATION_KEYS {
        config.remove(key);
    }
    strip_text_response_format(&mut config);
    if let Some(sampling) = &req.sampling {
        for (key, value) in [
            ("topK", sampling.top_k.map(Value::from)),
            ("seed", sampling.seed.map(Value::from)),
            (
                "presencePenalty",
                sampling.presence_penalty.map(Value::from),
            ),
            (
                "frequencyPenalty",
                sampling.frequency_penalty.map(Value::from),
            ),
        ] {
            if let Some(value) = value {
                config.insert(key.into(), value);
            }
        }
    }
    if let Some(logprobs) = &req.logprobs {
        config.insert("responseLogprobs".into(), json!(logprobs.enabled));
        if logprobs.enabled
            && let Some(count) = logprobs.top_k
        {
            config.insert("logprobs".into(), json!(count));
        }
    }
    if req.response_format.is_some() || is_typed_response_mime(&config) {
        for key in RESPONSE_SCHEMA_KEYS {
            config.remove(key);
        }
    }
    if let Some(temperature) = req.temperature {
        config.insert("temperature".into(), Value::from(temperature));
    }
    if let Some(top_p) = req.top_p {
        config.insert("topP".into(), Value::from(top_p));
    }
    if let Some(max_tokens) = req.max_output_tokens {
        config.insert("maxOutputTokens".into(), Value::from(max_tokens));
    }
    if let Some(stop) = &req.stop {
        config.insert(
            "stopSequences".into(),
            match stop {
                StopControl::Single(stop) => json!([stop]),
                StopControl::Multiple(stops) => json!(stops),
            },
        );
    }
    if let Some(format) = &req.response_format {
        let text_format = req
            .extra_body
            .get(GEMINI_TEXT_FORMAT_KEY)
            .and_then(Value::as_bool)
            == Some(true);
        insert_response_format(&mut config, format, text_format);
    }
    let (mut thinking, native) = match config.remove("thinkingConfig") {
        Some(Value::Object(thinking)) => (thinking, ctx.same_family),
        _ => (Map::new(), false),
    };
    for key in TYPED_THINKING_KEYS {
        thinking.remove(key);
    }
    if let Some(reasoning) = &req.reasoning {
        insert_thinking_controls(&mut thinking, reasoning, ctx, native);
    }
    if !thinking.is_empty() {
        config.insert("thinkingConfig".into(), Value::Object(thinking));
    }
    insert_image_output(&mut config, req, ctx);
    config
}

/// Legacy `responseMimeType` placement, or the modern `responseFormat.text` placement when the
/// source request used it. Legacy `text/x.enum` always uses the native `responseSchema`.
fn insert_response_format(
    config: &mut Map<String, Value>,
    format: &ResponseFormat,
    text_format: bool,
) {
    let schema = match format {
        ResponseFormat::JsonSchema { json_schema } => Some(json_schema),
        _ => None,
    };
    let enum_format = schema.is_some_and(|schema| {
        schema
            .extra_body
            .get(GEMINI_ENUM_FORMAT_KEY)
            .and_then(Value::as_bool)
            == Some(true)
    });
    if text_format && !enum_format {
        let native = object_member(config, "responseFormat");
        let text = object_member(native, "text");
        text.insert(
            "mimeType".into(),
            json!(if matches!(format, ResponseFormat::Text) {
                "TEXT_PLAIN"
            } else {
                "APPLICATION_JSON"
            }),
        );
        if let Some(schema) = schema {
            text.insert("schema".into(), schema.schema.clone());
        }
        return;
    }
    config.insert(
        "responseMimeType".into(),
        json!(if matches!(format, ResponseFormat::Text) {
            "text/plain"
        } else if enum_format {
            "text/x.enum"
        } else {
            "application/json"
        }),
    );
    if let Some(schema) = schema {
        if enum_format {
            config.insert(
                "responseSchema".into(),
                native_schema_types(&schema.schema, true),
            );
        } else {
            config.insert("responseJsonSchema".into(), schema.schema.clone());
        }
    }
}

fn insert_thinking_controls(
    config: &mut Map<String, Value>,
    reasoning: &ReasoningConfig,
    ctx: &EncodeContext<'_>,
    native: bool,
) {
    let dynamic = matches!(
        reasoning.mode,
        Some(ReasoningMode::Adaptive | ReasoningMode::Enabled)
    );
    if native {
        // Gemini accepts legacy budgets on level-based models. The provider, not the
        // capability catalog, maps them or rejects conflicting native controls.
        if reasoning.disabled() {
            config.insert("thinkingBudget".into(), json!(0));
        } else if let Some(budget) = reasoning.budget_tokens {
            config.insert("thinkingBudget".into(), Value::from(budget));
        } else if dynamic {
            config.insert("thinkingBudget".into(), json!(-1));
        }
        if !reasoning.disabled()
            && let Some(level) = &reasoning.effort
        {
            config.insert(
                "thinkingLevel".into(),
                Value::String(level.as_str().to_ascii_uppercase()),
            );
        }
        if let Some(summary) = &reasoning.summary {
            config.insert(
                "includeThoughts".into(),
                Value::Bool(*summary != ReasoningSummaryMode::None),
            );
        }
        return;
    }
    let caps = ctx.capabilities;
    let tiers = ctx.effective_budget_tiers();
    let disabled = match caps.reasoning_style {
        ReasoningStyle::Unsupported => return,
        ReasoningStyle::Budget => {
            let requested = if reasoning.disabled() {
                Some(0)
            } else {
                reasoning.budget_tokens.or_else(|| {
                    reasoning
                        .effort
                        .as_ref()
                        .and_then(|effort| effort_to_budget(effort, tiers))
                })
            };
            if let Some(budget) = requested {
                let budget = if budget == 0 && caps.budget_can_disable {
                    0
                } else {
                    let budget = budget.max(caps.budget_min.unwrap_or_default());
                    caps.budget_max.map_or(budget, |max| budget.min(max))
                };
                config.insert("thinkingBudget".into(), Value::from(budget));
            } else if dynamic && reasoning.effort.is_none() {
                config.insert("thinkingBudget".into(), json!(-1));
            }
            requested == Some(0)
        }
        ReasoningStyle::Effort | ReasoningStyle::AdaptiveEffort => {
            let inferred;
            let effort = if reasoning.disabled() {
                Some(&ReasoningEffort::None)
            } else if let Some(effort) = &reasoning.effort {
                Some(effort)
            } else {
                inferred = reasoning
                    .budget_tokens
                    .map(|budget| budget_to_effort(budget, tiers));
                inferred.as_ref()
            };
            if let Some(level) =
                effort.and_then(|effort| nearest_level(&caps.supported_efforts, effort))
            {
                config.insert("thinkingLevel".into(), json!(level));
            }
            effort == Some(&ReasoningEffort::None)
        }
    };
    // Asking for more computation does not request a visible reasoning summary.
    if reasoning.summary.is_some()
        || reasoning.display.is_some()
        || (!disabled
            && (dynamic || reasoning.effort.is_some() || reasoning.budget_tokens.is_some()))
    {
        // The structured Chat vendor control opts in unless `exclude` is set;
        // plain reasoning_effort and Responses effort alone are private.
        let chat = reasoning.extra_body.get(CHAT_REASONING_CONFIG_EXTRA_KEY);
        let include = reasoning.display != Some(ReasoningDisplay::Omitted)
            && !chat.is_some_and(|settings| settings["exclude"] == true)
            && reasoning.summary.as_ref().map_or(
                reasoning.display == Some(ReasoningDisplay::Summarized) || chat.is_some(),
                |summary| *summary != ReasoningSummaryMode::None,
            );
        config.insert("includeThoughts".into(), Value::Bool(include));
    }
}

/// Picks the closest available Gemini wire level, breaking ties toward the higher level.
fn nearest_level(supported: &[ReasoningEffort], effort: &ReasoningEffort) -> Option<&'static str> {
    use ReasoningEffort::{High, Low, Medium, Minimal};

    let target = match effort {
        ReasoningEffort::None | Minimal => 0,
        Low => 1,
        Medium => 2,
        High | ReasoningEffort::XHigh | ReasoningEffort::Max => 3,
        ReasoningEffort::Custom(_) => return None,
    };
    [
        (Minimal, "MINIMAL"),
        (Low, "LOW"),
        (Medium, "MEDIUM"),
        (High, "HIGH"),
    ]
    .into_iter()
    .enumerate()
    .filter(|(_, (effort, _))| supported.contains(effort))
    .min_by_key(|(rank, _)| (rank.abs_diff(target), Reverse(*rank)))
    .map(|(_, (_, wire))| wire)
}

/// Explicit Images requests always ask for image output; a declared `image_generation`
/// tool applies only to image-capable models and is otherwise a dropped definition.
fn insert_image_output(config: &mut Map<String, Value>, req: &UrpRequest, ctx: &EncodeContext<'_>) {
    const RATIOS: [(u32, u32); 14] = [
        (1, 1),
        (2, 3),
        (3, 2),
        (3, 4),
        (4, 3),
        (4, 5),
        (5, 4),
        (9, 16),
        (16, 9),
        (21, 9),
        (1, 4),
        (4, 1),
        (1, 8),
        (8, 1),
    ];
    const TIERS: [&str; 4] = ["512", "1K", "2K", "4K"];

    let caps = ctx.capabilities;
    if let Some(modalities) = &req.output_modalities {
        config.insert(
            "responseModalities".into(),
            json!(
                modalities
                    .iter()
                    .map(|m| m.to_ascii_uppercase())
                    .collect::<Vec<_>>()
            ),
        );
    }
    let size = if let Some(options) = &req.image_generation {
        insert_native_image_fields(
            config,
            options,
            req.extra_body.get(crate::urp::GEMINI_IMAGE_FORMAT_KEY),
        );
        options.size.as_deref()
    } else if caps.image_output {
        let Some(tool) = req.tools.iter().flatten().find(|tool| {
            matches!(
                gemini_tool_mapping(tool, ctx.tool_rules),
                Some(GeminiToolMapping::ImageOutput)
            )
        }) else {
            return;
        };
        let field = |key: &str| {
            tool.config
                .as_ref()
                .and_then(|config| config.get(key))
                .or_else(|| tool.extra_body.get(key))
                .and_then(Value::as_str)
        };
        let options = crate::urp::ImageGenerationOptions {
            output_format: field("output_format").map(str::to_owned),
            background: field("background").map(str::to_owned),
            ..Default::default()
        };
        insert_native_image_fields(config, &options, None);
        field("size")
    } else {
        return;
    };
    if !req
        .extra_body
        .contains_key(crate::urp::GEMINI_IMAGE_FORMAT_KEY)
    {
        config
            .entry("responseModalities")
            .or_insert_with(|| json!(["TEXT", "IMAGE"]));
    }

    let dimension = |value: &str| value.trim().parse::<u32>().ok().filter(|&value| value > 0);
    let Some((width, height)) = size.and_then(|size| {
        size.split_once('x')
            .and_then(|(w, h)| dimension(w).zip(dimension(h)))
    }) else {
        return;
    };

    let native = object_member(config, "imageConfig");
    native.entry("aspectRatio").or_insert_with(|| {
        let ratios = if caps.extended_image_ratios {
            &RATIOS[..]
        } else {
            &RATIOS[..10]
        };
        let target = (f64::from(width) / f64::from(height)).ln();
        let ((w, h), _) = ratios
            .iter()
            .map(|&(w, h)| ((w, h), ((f64::from(w) / f64::from(h)).ln() - target).abs()))
            .min_by(|(_, left), (_, right)| left.total_cmp(right))
            .expect("Gemini has at least one supported aspect ratio");
        Value::String(format!("{w}:{h}"))
    });
    if !native.contains_key("imageSize") {
        // Longest documented edge across aspect ratios for the first three tiers.
        let wanted = match width.max(height) {
            0..=792 => 0,
            793..=1584 => 1,
            1585..=3168 => 2,
            _ => 3,
        };
        // Prefer the smallest available tier that fits; otherwise use the largest available.
        if let Some((_, tier)) = TIERS
            .into_iter()
            .enumerate()
            .filter(|(_, tier)| caps.image_sizes.iter().any(|supported| supported == *tier))
            .min_by_key(|(rank, _)| (*rank < wanted, rank.abs_diff(wanted)))
        {
            native.insert("imageSize".into(), json!(tier));
        }
    }
}

fn insert_native_image_fields(
    config: &mut Map<String, Value>,
    options: &crate::urp::ImageGenerationOptions,
    placement: Option<&Value>,
) {
    use crate::urp::decode::gemini::image::{RATIOS, SIZES};
    let modern = |key: &str| {
        placement
            .and_then(Value::as_array)
            .is_some_and(|keys| keys.iter().any(|k| k.as_str() == Some(key)))
    };
    if modern("imageConfig") {
        object_member(config, "imageConfig");
    }
    if modern("image") {
        object_member(object_member(config, "responseFormat"), "image");
    }
    for (key, value, prefix, entries) in [
        (
            "aspectRatio",
            options.aspect_ratio.as_deref(),
            "ASPECT_RATIO_",
            RATIOS,
        ),
        (
            "imageSize",
            options.resolution.as_deref(),
            "IMAGE_SIZE_",
            SIZES,
        ),
    ] {
        if let Some(value) = value {
            if modern(key) {
                let encoded = entries
                    .iter()
                    .find(|(v, _)| *v == value)
                    .map_or_else(|| value.to_owned(), |(_, name)| format!("{prefix}{name}"));
                object_member(object_member(config, "responseFormat"), "image")
                    .insert(key.into(), json!(encoded));
            } else {
                object_member(config, "imageConfig").insert(key.into(), json!(value));
            }
        }
    }
    if let Some(background) = &options.background {
        object_member(config, "imageConfig")
            .insert("background".into(), json!(background.to_ascii_uppercase()));
    }
    if let Some(task) = &options.task {
        object_member(config, "imageConfig").insert("task".into(), json!(task));
    }
    for (key, value) in [
        (
            "mimeType",
            options.output_format.as_deref().and_then(|s| match s {
                "png" => Some("IMAGE_PNG"),
                "jpeg" | "jpg" => Some("IMAGE_JPEG"),
                _ if placement.is_some() => Some(s),
                _ => None,
            }),
        ),
        (
            "delivery",
            options.response_format.as_deref().and_then(|s| match s {
                "url" => Some("URI"),
                "b64_json" => Some("INLINE"),
                _ if placement.is_some() => Some(s),
                _ => None,
            }),
        ),
    ] {
        if let Some(value) = value {
            object_member(object_member(config, "responseFormat"), "image")
                .insert(key.into(), json!(value));
        }
    }
}
