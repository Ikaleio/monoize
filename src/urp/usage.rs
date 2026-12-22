use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::collections::HashMap;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ModalityBreakdown {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub document_tokens: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheWriteTokensDetails {
    #[serde(
        default,
        deserialize_with = "crate::urp::decode::deserialize_u64ish_default"
    )]
    pub ttl_30m_tokens: u64,
    #[serde(
        default,
        deserialize_with = "crate::urp::decode::deserialize_u64ish_default"
    )]
    pub ttl_12h_tokens: u64,
    #[serde(flatten)]
    pub extra_body: HashMap<String, Value>,
}

impl CacheWriteTokensDetails {
    pub(crate) fn from_wire(value: Option<&Value>) -> Option<Self> {
        let mut split = Self::deserialize(value.filter(|v| v.is_object())?).ok()?;
        split
            .extra_body
            .retain(|key, _| !super::is_internal_key(key));
        Some(split)
    }

    pub(crate) fn total(&self) -> u64 {
        self.ttl_30m_tokens.saturating_add(self.ttl_12h_tokens)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct InputDetails {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_tokens_details: Option<CacheWriteTokensDetails>,
    #[serde(default)]
    pub standard_tokens: u64,
    #[serde(default)]
    pub cache_read_tokens: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_read_modality_breakdown: Option<ModalityBreakdown>,
    #[serde(default)]
    pub cache_creation_tokens: u64,
    #[serde(default)]
    pub cache_creation_5m_tokens: u64,
    #[serde(default)]
    pub cache_creation_1h_tokens: u64,
    #[serde(default)]
    pub tool_prompt_tokens: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_prompt_modality_breakdown: Option<ModalityBreakdown>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modality_breakdown: Option<ModalityBreakdown>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OutputDetails {
    /// True when the upstream total accounts for reasoning outside the reported output.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reasoning_is_separate: bool,
    #[serde(default)]
    pub standard_tokens: u64,
    #[serde(default)]
    pub reasoning_tokens: u64,
    #[serde(default)]
    pub accepted_prediction_tokens: u64,
    #[serde(default)]
    pub rejected_prediction_tokens: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modality_breakdown: Option<ModalityBreakdown>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Usage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iterations: Option<Vec<UsageIteration>>,
    /// Wire decoders can normalize missing counts to zero. Probe settlement needs to distinguish that from a reported zero.
    #[serde(skip)]
    pub reported_token_counts: bool,
    pub input_tokens: u64,
    pub output_tokens: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_details: Option<InputDetails>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_details: Option<OutputDetails>,
    #[serde(flatten)]
    pub extra_body: HashMap<String, Value>,
}

impl Usage {
    /// Inclusive output for pricing and its breakdown. Wire counters stay as reported.
    pub(crate) fn billable_output_tokens(&self) -> u64 {
        match &self.output_details {
            Some(details) if details.reasoning_is_separate => {
                self.output_tokens.saturating_add(details.reasoning_tokens)
            }
            _ => self.output_tokens,
        }
    }

    pub fn total_tokens(&self) -> u64 {
        let usage = self.accounting();
        usage.input_tokens.saturating_add(usage.output_tokens)
    }

    pub fn cached_tokens(&self) -> Option<u64> {
        self.accounting()
            .input_details
            .as_ref()
            .map(|d| d.cache_read_tokens)
            .filter(|&v| v > 0)
    }

    pub fn reasoning_tokens(&self) -> Option<u64> {
        self.accounting()
            .output_details
            .as_ref()
            .map(|d| d.reasoning_tokens)
            .filter(|&v| v > 0)
    }

    /// Returns inclusive operation counters without counting primary-generation counters twice.
    pub fn accounting(&self) -> Cow<'_, Usage> {
        let Some(iterations) = self.iterations.as_ref().filter(|v| !v.is_empty()) else {
            return Cow::Borrowed(self);
        };
        let mut total = Usage {
            extra_body: self.extra_body.clone(),
            ..Usage::default()
        };
        macro_rules! add { ($target:ident,$source:ident;$($field:ident),+) => { $($target.$field = $target.$field.saturating_add($source.$field);)+ }; }
        for iteration in iterations {
            let source = &iteration.usage;
            add!(total,source;input_tokens,output_tokens);
            if let Some(source) = &source.input_details {
                let target = total
                    .input_details
                    .get_or_insert_with(InputDetails::default);
                add!(target,source;standard_tokens,cache_read_tokens,cache_creation_tokens,cache_creation_5m_tokens,cache_creation_1h_tokens,tool_prompt_tokens);
                if let Some(split) = &source.cache_write_tokens_details {
                    let total = target
                        .cache_write_tokens_details
                        .get_or_insert_with(Default::default);
                    add!(total,split;ttl_30m_tokens,ttl_12h_tokens);
                }
                add_modality(&mut target.modality_breakdown, &source.modality_breakdown);
                add_modality(
                    &mut target.cache_read_modality_breakdown,
                    &source.cache_read_modality_breakdown,
                );
                add_modality(
                    &mut target.tool_prompt_modality_breakdown,
                    &source.tool_prompt_modality_breakdown,
                );
            }
            if let Some(source) = &source.output_details {
                let target = total
                    .output_details
                    .get_or_insert_with(OutputDetails::default);
                add!(target,source;standard_tokens,reasoning_tokens,accepted_prediction_tokens,rejected_prediction_tokens);
                add_modality(&mut target.modality_breakdown, &source.modality_breakdown);
            }
        }
        Cow::Owned(total)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageIteration {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(flatten)]
    pub usage: Usage,
}

pub fn decode_messages_iterations(value: Option<&Value>) -> Option<Vec<UsageIteration>> {
    let values = value?.as_array()?;
    values
        .iter()
        .map(|value| {
            let mut usage = super::decode::anthropic::decode_usage(value)?;
            usage.iterations = None;
            usage.extra_body.remove("type");
            Some(UsageIteration {
                kind: value.get("type")?.as_str()?.to_owned(),
                usage,
            })
        })
        .collect()
}

fn add_modality(target: &mut Option<ModalityBreakdown>, source: &Option<ModalityBreakdown>) {
    if let Some(source) = source {
        let target = target.get_or_insert_with(Default::default);
        macro_rules! add { ($($field:ident),+) => { $(if let Some(value) = source.$field { target.$field = Some(target.$field.unwrap_or(0).saturating_add(value)); })+ }; }
        add!(
            text_tokens,
            image_tokens,
            audio_tokens,
            video_tokens,
            document_tokens
        );
    }
}

pub fn strip_modality(extra: &mut HashMap<String, Value>) {
    for key in [
        "text_tokens",
        "image_tokens",
        "audio_tokens",
        "video_tokens",
        "document_tokens",
    ] {
        extra.remove(key);
    }
}

pub fn write_modality(value: &mut Value, modality: &Option<ModalityBreakdown>) {
    let Some(object) = value.as_object_mut() else {
        return;
    };
    for key in [
        "text_tokens",
        "image_tokens",
        "audio_tokens",
        "video_tokens",
        "document_tokens",
    ] {
        object.remove(key);
    }
    if let Some(modality) = modality
        && let Ok(Value::Object(fields)) = serde_json::to_value(modality)
    {
        object.extend(fields);
    }
}

pub(crate) fn parse_modality_breakdown_from_detail_object(
    detail: Option<&Map<String, Value>>,
) -> Option<ModalityBreakdown> {
    let detail = detail?;
    let modality = detail
        .get("modality_breakdown")
        .and_then(|v| v.as_object())
        .unwrap_or(detail);
    let breakdown = ModalityBreakdown {
        text_tokens: modality.get("text_tokens").and_then(|v| v.as_u64()),
        image_tokens: modality.get("image_tokens").and_then(|v| v.as_u64()),
        audio_tokens: modality.get("audio_tokens").and_then(|v| v.as_u64()),
        video_tokens: modality.get("video_tokens").and_then(|v| v.as_u64()),
        document_tokens: modality.get("document_tokens").and_then(|v| v.as_u64()),
    };
    if breakdown.text_tokens.is_some()
        || breakdown.image_tokens.is_some()
        || breakdown.audio_tokens.is_some()
        || breakdown.video_tokens.is_some()
        || breakdown.document_tokens.is_some()
    {
        Some(breakdown)
    } else {
        None
    }
}

pub(crate) fn parse_cache_read_modality_breakdown_from_detail_object(
    detail: Option<&Map<String, Value>>,
) -> Option<ModalityBreakdown> {
    let detail = detail?;
    for key in [
        "cache_read_tokens_details",
        "cached_tokens_details",
        "cached_input_tokens_details",
    ] {
        if let Some(breakdown) =
            parse_modality_breakdown_from_detail_object(detail.get(key).and_then(|v| v.as_object()))
        {
            return Some(breakdown);
        }
    }

    let breakdown = ModalityBreakdown {
        text_tokens: detail
            .get("cache_read_text_tokens")
            .or_else(|| detail.get("cached_text_tokens"))
            .or_else(|| detail.get("cached_input_text_tokens"))
            .and_then(|v| v.as_u64()),
        image_tokens: detail
            .get("cache_read_image_tokens")
            .or_else(|| detail.get("cached_image_tokens"))
            .or_else(|| detail.get("cached_input_image_tokens"))
            .and_then(|v| v.as_u64()),
        audio_tokens: detail
            .get("cache_read_audio_tokens")
            .or_else(|| detail.get("cached_audio_tokens"))
            .or_else(|| detail.get("cached_input_audio_tokens"))
            .and_then(|v| v.as_u64()),
        video_tokens: detail
            .get("cache_read_video_tokens")
            .or_else(|| detail.get("cached_video_tokens"))
            .or_else(|| detail.get("cached_input_video_tokens"))
            .and_then(|v| v.as_u64()),
        document_tokens: detail
            .get("cache_read_document_tokens")
            .or_else(|| detail.get("cached_document_tokens"))
            .or_else(|| detail.get("cached_input_document_tokens"))
            .and_then(|v| v.as_u64()),
    };
    if breakdown.text_tokens.is_some()
        || breakdown.image_tokens.is_some()
        || breakdown.audio_tokens.is_some()
        || breakdown.video_tokens.is_some()
        || breakdown.document_tokens.is_some()
    {
        Some(breakdown)
    } else {
        None
    }
}

/// PC9a: stream chunks share the non-stream Chat usage parser.
pub(crate) fn parse_usage_from_chat_object(obj: &Value) -> Option<Usage> {
    let usage = obj.get("usage")?.as_object()?;
    [
        "prompt_tokens",
        "input_tokens",
        "completion_tokens",
        "output_tokens",
    ]
    .iter()
    .any(|key| usage.contains_key(*key))
    .then(|| super::decode::openai_chat::parse_chat_usage(usage))
}

pub(crate) fn parse_usage_from_responses_object(obj: &Value) -> Option<Usage> {
    let usage = obj
        .get("usage")
        .or_else(|| obj.get("response").and_then(|v| v.get("usage")))?;
    let usage = usage.as_object()?;
    usage
        .get("input_tokens")
        .or_else(|| usage.get("prompt_tokens"))
        .and_then(super::decode::value_to_u64)?;
    usage
        .get("output_tokens")
        .or_else(|| usage.get("completion_tokens"))
        .and_then(super::decode::value_to_u64)?;
    Some(super::decode::openai_responses::parse_usage_from_responses(
        usage,
    ))
}

/// Metering uses the same parser as response decoding so both agree on every counter.
pub(crate) fn parse_usage_from_gemini_object(obj: &Value) -> Option<Usage> {
    super::decode::gemini::parse_usage(obj.get("usageMetadata")?.as_object()?).ok()
}
