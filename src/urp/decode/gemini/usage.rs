//! Gemini `usageMetadata` decoding (PG6, PG6a). Response decoding, stream decoding, and stream
//! metering share this parser.

use crate::urp::decode::{
    deserialize_u64ish_default, deserialize_u64ish_optional, retain_wire_extra_fields,
};
use crate::urp::{
    GEMINI_MODALITY_ORDER_KEY, InputDetails, ModalityBreakdown, OutputDetails, Usage,
};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::HashMap;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiUsage {
    #[serde(
        default,
        deserialize_with = "deserialize_u64ish_optional",
        alias = "prompt_token_count"
    )]
    prompt_token_count: Option<u64>,
    #[serde(
        default,
        deserialize_with = "deserialize_u64ish_optional",
        alias = "candidates_token_count"
    )]
    candidates_token_count: Option<u64>,
    #[serde(
        default,
        deserialize_with = "deserialize_u64ish_default",
        alias = "thoughts_token_count",
        alias = "reasoning_tokens",
        alias = "reasoning_output_token_count"
    )]
    thoughts_token_count: u64,
    #[serde(
        default,
        deserialize_with = "deserialize_u64ish_default",
        alias = "cached_content_token_count",
        alias = "cached_tokens",
        alias = "cache_read_tokens",
        alias = "cache_read_input_tokens"
    )]
    cached_content_token_count: u64,
    #[serde(
        default,
        deserialize_with = "deserialize_u64ish_default",
        alias = "cache_creation_input_tokens",
        alias = "cache_write_tokens",
        alias = "cacheCreationTokenCount",
        alias = "cache_creation_token_count"
    )]
    cache_creation_tokens: u64,
    #[serde(default, rename = "cacheWriteTokensDetails")]
    cache_write_tokens_details: Option<Value>,
    #[serde(
        default,
        deserialize_with = "deserialize_u64ish_default",
        alias = "toolUsePromptTokenCount",
        alias = "tool_use_prompt_token_count",
        alias = "toolPromptInputTokenCount",
        alias = "tool_prompt_input_token_count",
        alias = "tool_prompt_tokens"
    )]
    tool_prompt_tokens: u64,
    #[serde(
        default,
        deserialize_with = "deserialize_u64ish_default",
        alias = "accepted_prediction_token_count",
        alias = "accepted_prediction_tokens",
        alias = "acceptedPredictionOutputTokenCount"
    )]
    accepted_prediction_token_count: u64,
    #[serde(
        default,
        deserialize_with = "deserialize_u64ish_default",
        alias = "rejected_prediction_token_count",
        alias = "rejected_prediction_tokens",
        alias = "rejectedPredictionOutputTokenCount"
    )]
    rejected_prediction_token_count: u64,
    #[serde(flatten)]
    extra: HashMap<String, Value>,
}

impl TryFrom<GeminiUsage> for Usage {
    type Error = String;

    fn try_from(mut value: GeminiUsage) -> Result<Self, Self::Error> {
        retain_wire_extra_fields(&mut value.extra);
        let mut order = Map::new();
        let mut details = |key: &str| parse_modality(value.extra.remove(key)?, key, &mut order);
        let input_modality = details("promptTokensDetails");
        let cache_modality = details("cacheTokensDetails");
        let output_modality = details("candidatesTokensDetails");
        let tool_prompt_modality = details("toolUsePromptTokensDetails");
        // Usage extras carry counters only; enum metadata such as `serviceTier` is not usage.
        value.extra.retain(|_, value| value.is_number());
        if !order.is_empty() {
            // Only the order is native shape. Counts and their deletion belong to URP.
            value
                .extra
                .insert(GEMINI_MODALITY_ORDER_KEY.into(), Value::Object(order));
        }
        let input_tokens = value
            .prompt_token_count
            .unwrap_or(0)
            .checked_add(value.tool_prompt_tokens)
            .ok_or_else(|| "Gemini input token total overflow".to_string())?;
        let output_tokens = value
            .candidates_token_count
            .unwrap_or(0)
            .checked_add(value.thoughts_token_count)
            .ok_or_else(|| "Gemini output token total overflow".to_string())?;
        let split = crate::urp::CacheWriteTokensDetails::from_wire(
            value.cache_write_tokens_details.as_ref(),
        );
        let input_details = (split.is_some()
            || value.cached_content_token_count > 0
            || value.cache_creation_tokens > 0
            || value.tool_prompt_tokens > 0
            || input_modality.is_some()
            || cache_modality.is_some()
            || tool_prompt_modality.is_some())
        .then_some(InputDetails {
            standard_tokens: 0,
            cache_read_tokens: value.cached_content_token_count,
            cache_read_modality_breakdown: cache_modality,
            cache_creation_tokens: value
                .cache_creation_tokens
                .max(split.as_ref().map_or(0, |s| s.total())),
            cache_write_tokens_details: split,
            cache_creation_5m_tokens: 0,
            cache_creation_1h_tokens: 0,
            tool_prompt_tokens: value.tool_prompt_tokens,
            tool_prompt_modality_breakdown: tool_prompt_modality,
            modality_breakdown: input_modality,
        });
        let output_details = (value.thoughts_token_count > 0
            || value.accepted_prediction_token_count > 0
            || value.rejected_prediction_token_count > 0
            || output_modality.is_some())
        .then_some(OutputDetails {
            reasoning_is_separate: false,
            standard_tokens: 0,
            reasoning_tokens: value.thoughts_token_count,
            accepted_prediction_tokens: value.accepted_prediction_token_count,
            rejected_prediction_tokens: value.rejected_prediction_token_count,
            modality_breakdown: output_modality,
        });

        Ok(Usage {
            iterations: None,
            reported_token_counts: value.prompt_token_count.is_some()
                && value.candidates_token_count.is_some(),
            input_tokens,
            output_tokens,
            input_details,
            output_details,
            extra_body: value.extra,
        })
    }
}

fn parse_modality(
    value: Value,
    key: &str,
    order: &mut Map<String, Value>,
) -> Option<ModalityBreakdown> {
    let mut result = ModalityBreakdown::default();
    let entries = value.as_array()?;
    let mut names = Vec::new();
    for entry in entries {
        let count = entry.get("tokenCount").and_then(|value| {
            value
                .as_u64()
                .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
        });
        let Some(name) = entry.get("modality").and_then(Value::as_str) else {
            continue;
        };
        match name {
            "TEXT" => result.text_tokens = count,
            "IMAGE" => result.image_tokens = count,
            "AUDIO" => result.audio_tokens = count,
            "VIDEO" => result.video_tokens = count,
            "DOCUMENT" => result.document_tokens = count,
            _ => continue,
        }
        if entries.len() > 1 && !names.contains(&name) {
            names.push(name);
        }
    }
    if names.len() > 1 {
        order.insert(key.into(), serde_json::json!(names));
    }
    Some(result)
}

/// Decodes one cumulative `usageMetadata` snapshot. `totalTokenCount` is derived, not stored.
pub(crate) fn parse_usage(obj: &Map<String, Value>) -> Result<Usage, String> {
    let mut native = obj.clone();
    native.remove("totalTokenCount");
    serde_json::from_value::<GeminiUsage>(Value::Object(native))
        .map_err(|err| format!("invalid Gemini usage metadata: {err}"))?
        .try_into()
}
