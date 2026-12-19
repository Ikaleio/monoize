use crate::urp::{
    FinishReason, IMAGE_CACHED_TOKENS_PRESENT_EXTRA_KEY, IMAGE_MIME_TYPE_PRESENT_EXTRA_KEY,
    ImageSource, InputDetails, ModalityBreakdown, Node, OrdinaryRole, OutputDetails,
    RESPONSES_IMAGE_GENERATION_CALL_EXTRA_KEY, UrpResponse, Usage,
};
use serde_json::Value;
use std::collections::HashMap;

pub fn decode_response(value: &Value, model: &str) -> Result<UrpResponse, String> {
    let obj = value.as_object().ok_or("response is not an object")?;
    let mut generation = crate::urp::ImageGenerationMetadata::from_object(obj);
    if obj.get("svg_usage").is_some_and(|v| !v.is_null()) && generation.svg_usage.is_none() {
        return Err("invalid svg_usage in image response".into());
    }
    let created_at = obj
        .get("created")
        .and_then(Value::as_i64)
        .or_else(|| obj.get("created_at").and_then(Value::as_i64));
    let id = created_at
        .map(|v| v.to_string())
        .unwrap_or_else(|| format!("img-{}", uuid::Uuid::new_v4()));

    let data = obj
        .get("data")
        .and_then(|v| v.as_array())
        .ok_or("missing data array in image response")?;

    let mut output: Vec<Node> = Vec::new();
    for item in data {
        let item_obj = item.as_object().ok_or("data item is not an object")?;
        let svg_usage = generation.svg_usage.take();
        let mut image_generation = generation.clone();
        image_generation.svg_usage = svg_usage;
        image_generation.revised_prompt = item_obj
            .get("revised_prompt")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let reported_mime = reported_image_mime(item);
        apply_reported_output_format(&mut image_generation, reported_mime.as_deref());
        let mut metadata = crate::urp::MediaMetadata {
            image_generation,
            ..Default::default()
        };
        let mut extra_body = HashMap::new();
        mark_image_mime_type(item, &mut extra_body);
        let source = if let Some(b64) = item_obj
            .get("b64_json")
            .and_then(|v| v.as_str())
            .filter(|value| !value.trim().is_empty())
        {
            extra_body.insert(
                RESPONSES_IMAGE_GENERATION_CALL_EXTRA_KEY.to_string(),
                Value::Object(Default::default()),
            );
            ImageSource::Base64 {
                media_type: image_media_type(reported_mime, generation.output_format.as_deref()),
                data: b64.to_string(),
            }
        } else if let Some(url) = item_obj
            .get("url")
            .and_then(|v| v.as_str())
            .filter(|value| !value.trim().is_empty())
        {
            metadata.media_type = reported_mime;
            ImageSource::Url {
                url: url.to_string(),
                detail: None,
            }
        } else {
            continue;
        };
        output.push(Node::Image {
            metadata,
            id: None,
            role: OrdinaryRole::Assistant,
            source,
            extra_body,
        });
    }

    if output.is_empty() {
        return Err("no images found in upstream response".to_string());
    }

    let usage = obj.get("usage").and_then(parse_image_usage);

    Ok(UrpResponse {
        outcome: None,
        id,
        model: model.to_string(),
        created_at,
        output,
        finish_reason: Some(FinishReason::Stop),
        usage,
        extra_body: HashMap::new(),
    })
}

/// The source always needs a MIME type, but only a native `mime_type` owns that wire field.
pub(crate) fn mark_image_mime_type(payload: &Value, extra_body: &mut HashMap<String, Value>) {
    if payload
        .get("mime_type")
        .and_then(Value::as_str)
        .is_some_and(|value| !value.trim().is_empty())
    {
        extra_body.insert(IMAGE_MIME_TYPE_PRESENT_EXTRA_KEY.into(), Value::Bool(true));
    }
}

pub(crate) fn image_media_type(
    reported_mime: Option<String>,
    output_format: Option<&str>,
) -> String {
    reported_mime.unwrap_or_else(|| {
        match output_format {
            Some("jpeg" | "jpg") => "image/jpeg",
            Some("webp") => "image/webp",
            Some("jxl") => "image/jxl",
            Some("gif") => "image/gif",
            Some("svg") => "image/svg+xml",
            _ => "image/png",
        }
        .to_string()
    })
}

/// Explicit per-image type. `media_type` wins over xAI's `mime_type`.
/// `image/jpg` normalizes to `image/jpeg`. The PNG fallback is not explicit.
pub(crate) fn reported_image_mime(payload: &Value) -> Option<String> {
    let raw = ["media_type", "mime_type"].into_iter().find_map(|key| {
        payload
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    })?;
    let essence = crate::urp::media::mime_essence(raw);
    let normalized = if essence.eq_ignore_ascii_case("image/jpg") {
        "image/jpeg".to_string()
    } else if essence.is_empty() {
        raw.to_owned()
    } else {
        essence
    };
    Some(normalized)
}

pub(crate) fn apply_reported_output_format(
    generation: &mut crate::urp::ImageGenerationMetadata,
    reported_mime: Option<&str>,
) {
    if generation.output_format.is_some() {
        return;
    }
    let Some(mime) = reported_mime else {
        return;
    };
    let format = match crate::urp::media::mime_essence(mime).as_str() {
        "image/png" => Some("png"),
        "image/jpeg" => Some("jpeg"),
        "image/webp" => Some("webp"),
        "image/jxl" => Some("jxl"),
        "image/svg+xml" => Some("svg"),
        "image/gif" => Some("gif"),
        _ => None,
    };
    if let Some(format) = format {
        generation.output_format = Some(format.to_string());
    }
}

/// Parse an OpenAI Image API `usage` object (non-streaming response body or
/// streaming `*.completed` event payload, OIU-D6/OIU-S3a) into URP `Usage`.
pub(crate) fn parse_image_usage(usage_value: &Value) -> Option<Usage> {
    let usage_obj = usage_value.as_object()?;
    let input_tokens = usage_obj
        .get("input_tokens")
        .or_else(|| usage_obj.get("prompt_tokens"))
        .and_then(|v| v.as_u64());
    let output_tokens = usage_obj
        .get("output_tokens")
        .or_else(|| usage_obj.get("completion_tokens"))
        .and_then(|v| v.as_u64());

    let mut extra_body = HashMap::new();
    let input_details = usage_obj
        .get("input_tokens_details")
        .and_then(Value::as_object)
        .map(|id| {
            let cached_tokens = id
                .get("cached_tokens")
                .or_else(|| id.get("cache_read_tokens"))
                .and_then(Value::as_u64);
            // The typed counter cannot distinguish an explicit zero from an omitted field.
            if cached_tokens.is_some() {
                extra_body.insert(
                    IMAGE_CACHED_TOKENS_PRESENT_EXTRA_KEY.into(),
                    Value::Bool(true),
                );
            }
            InputDetails {
                cache_read_tokens: cached_tokens.unwrap_or_default(),
                cache_read_modality_breakdown: parse_cache_read_modality_breakdown(id),
                modality_breakdown: Some(parse_modality_breakdown(id)),
                ..Default::default()
            }
        });
    let output_details = usage_obj
        .get("output_tokens_details")
        .and_then(Value::as_object)
        .map(|od| OutputDetails {
            modality_breakdown: Some(parse_modality_breakdown(od)),
            ..Default::default()
        });

    Some(Usage {
        iterations: None,
        reported_token_counts: input_tokens.is_some() && output_tokens.is_some(),
        input_tokens: input_tokens.unwrap_or(0),
        output_tokens: output_tokens.unwrap_or(0),
        input_details,
        output_details,
        extra_body,
    })
}

fn parse_cache_read_modality_breakdown(
    obj: &serde_json::Map<String, Value>,
) -> Option<ModalityBreakdown> {
    crate::urp::usage::parse_cache_read_modality_breakdown_from_detail_object(Some(obj)).or_else(
        || {
            obj.get("cached_tokens_details")
                .filter(|value| value.is_object())
                .map(|_| ModalityBreakdown::default())
        },
    )
}

fn parse_modality_breakdown(obj: &serde_json::Map<String, Value>) -> ModalityBreakdown {
    ModalityBreakdown {
        text_tokens: obj.get("text_tokens").and_then(Value::as_u64),
        image_tokens: obj.get("image_tokens").and_then(Value::as_u64),
        ..Default::default()
    }
}
