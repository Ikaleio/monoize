use super::*;
use crate::urp::stream_decode::openai_image::image_event_created_at;

fn collect_response_text(resp: &urp::UrpResponse) -> String {
    let mut parts = Vec::new();
    for item in &resp.output {
        match item {
            urp::Node::Text { content, .. } | urp::Node::Refusal { content, .. }
                if !content.trim().is_empty() =>
            {
                parts.push(content.as_str());
            }
            _ => {}
        }
    }
    parts.join("\n")
}

/// One extracted image from a URP response.
pub(super) struct ExtractedImage<'a> {
    field: &'static str,
    value: &'a str,
    mime_type: Option<&'a str>,
    pub(super) created_at: Option<i64>,
    pub(super) generation: urp::ImageGenerationMetadata,
}

impl ExtractedImage<'_> {
    pub(super) fn write_item(self, fields: &mut Map<String, Value>) {
        fields.insert(self.field.into(), Value::String(self.value.to_owned()));
        if let Some(mime) = self.mime_type {
            fields.insert("mime_type".into(), Value::String(mime.to_owned()));
        }
        if let Some(prompt) = self.generation.revised_prompt {
            fields.insert("revised_prompt".into(), Value::String(prompt));
        }
    }
}

pub(super) fn image_item_mime<'a>(
    media_type: Option<&'a str>,
    extra_body: &HashMap<String, Value>,
) -> Option<&'a str> {
    media_type.filter(|value| {
        extra_body.contains_key(urp::IMAGE_MIME_TYPE_PRESENT_EXTRA_KEY) && !value.trim().is_empty()
    })
}

pub(super) fn extract_images_from_response(resp: &urp::UrpResponse) -> Vec<ExtractedImage<'_>> {
    let mut images = Vec::new();
    let mut text_parts = Vec::new();

    for item in &resp.output {
        match item {
            urp::Node::Image {
                role: urp::OrdinaryRole::Assistant,
                source,
                metadata,
                extra_body,
                ..
            } if metadata.thought != Some(true) => {
                let (field, value, media_type) = match source {
                    urp::ImageSource::Base64 { data, media_type } => {
                        ("b64_json", data, Some(media_type.as_str()))
                    }
                    urp::ImageSource::Url { url, .. } => {
                        ("url", url, metadata.media_type.as_deref())
                    }
                    urp::ImageSource::FileId { .. } => continue,
                };
                if value.trim().is_empty() {
                    continue;
                }
                images.push(ExtractedImage {
                    field,
                    value,
                    mime_type: image_item_mime(media_type, extra_body),
                    created_at: image_event_created_at(extra_body),
                    generation: metadata.image_generation.for_source(source),
                });
            }
            urp::Node::Text {
                role: urp::OrdinaryRole::Assistant,
                content,
                ..
            } if !content.trim().is_empty() => {
                text_parts.push(content.as_str());
            }
            _ => {}
        }
    }

    if !text_parts.is_empty() && !images.is_empty() {
        let revised = text_parts.join("");
        for img in &mut images {
            if img.generation.revised_prompt.is_none() {
                img.generation.revised_prompt = Some(revised.clone());
            }
        }
    }

    images
}

pub(super) fn image_upstream_error(
    code: Option<&str>,
    message: &str,
    kind: Option<&str>,
    param: Option<&str>,
    status: Option<u64>,
) -> AppError {
    let reported_code = code.map(str::to_owned);
    let code = code.unwrap_or("upstream_error");
    let status = status
        .filter(|v| (400..=599).contains(v))
        .and_then(|v| StatusCode::from_u16(v as u16).ok())
        .unwrap_or(match (code, kind) {
            (
                "invalid_value"
                | "invalid_request_error"
                | "unsupported_value"
                | "invalid_parameter",
                _,
            )
            | (_, Some("invalid_request_error")) => StatusCode::BAD_REQUEST,
            ("rate_limit_exceeded" | "rate_limit_error", _) => StatusCode::TOO_MANY_REQUESTS,
            _ => StatusCode::BAD_GATEWAY,
        });
    let mut err = AppError::new(status, code, message)
        .with_type(kind.unwrap_or_else(|| openai_error_type_for_status(status)))
        .with_upstream_error(None, reported_code, kind.map(str::to_owned), None);
    err.param = param.map(str::to_owned);
    err
}

pub(super) fn validate_image_subrequest_response(resp: &urp::UrpResponse) -> AppResult<()> {
    if let Some(outcome) = &resp.outcome
        && let Some(body) = outcome.failure_body(false)
    {
        let error = &body["error"];
        return Err(image_upstream_error(
            error["code"].as_str(),
            error["message"]
                .as_str()
                .unwrap_or("Upstream image request failed"),
            error["type"].as_str(),
            error["param"].as_str(),
            error["status"].as_u64(),
        ));
    }
    if !extract_images_from_response(resp).is_empty() {
        return Ok(());
    }
    let upstream_text = collect_response_text(resp);
    let detail = if upstream_text.is_empty() {
        "upstream response contained no images".to_string()
    } else {
        format!("upstream response contained no images. upstream output: {upstream_text}")
    };
    Err(AppError::new(
        StatusCode::BAD_GATEWAY,
        "upstream_error",
        detail,
    ))
}

pub(super) fn assemble_image_response(resp: urp::UrpResponse) -> AppResult<Response> {
    validate_image_subrequest_response(&resp)?;
    let mut data_items = Vec::new();
    let mut common_generation: Option<Map<String, Value>> = None;
    let images = extract_images_from_response(&resp);
    for img in images {
        let generation = img.generation.common_response_fields();
        if let Some(common) = &mut common_generation {
            common.retain(|key, value| generation.get(key) == Some(value));
        } else {
            common_generation = Some(generation);
        }
        let mut item = Map::new();
        img.write_item(&mut item);
        data_items.push(Value::Object(item));
    }
    let created = resp
        .created_at
        .unwrap_or_else(|| jiff::Timestamp::now().as_second());
    let mut response = common_generation.unwrap_or_default();
    response.insert("created".into(), Value::from(created));
    response.insert("data".into(), Value::Array(data_items));
    if let Some(usage) = &resp.usage {
        response.insert("usage".into(), image_usage_value(usage));
    }

    Ok(crate::payload::json_response(Value::Object(response)))
}

fn image_token_details(modality: &urp::ModalityBreakdown) -> Map<String, Value> {
    let mut fields = Map::new();
    if let Some(text) = modality.text_tokens {
        fields.insert("text_tokens".into(), Value::from(text));
    }
    if let Some(image) = modality.image_tokens {
        fields.insert("image_tokens".into(), Value::from(image));
    }
    fields
}

/// Both Images replies use the same typed counters, preserving omitted and explicit zero fields.
pub(super) fn image_usage_value(usage: &urp::Usage) -> Value {
    let usage = usage.accounting();
    let mut value = json!({
        "input_tokens": usage.input_tokens,
        "output_tokens": usage.output_tokens,
        "total_tokens": usage.total_tokens(),
    });
    if let Some(input) = &usage.input_details {
        let mut fields = input
            .modality_breakdown
            .as_ref()
            .map(image_token_details)
            .unwrap_or_default();
        if input.cache_read_tokens > 0
            || usage
                .extra_body
                .contains_key(urp::IMAGE_CACHED_TOKENS_PRESENT_EXTRA_KEY)
        {
            fields.insert("cached_tokens".into(), Value::from(input.cache_read_tokens));
        }
        if let Some(cached) = &input.cache_read_modality_breakdown {
            fields.insert(
                "cached_tokens_details".into(),
                Value::Object(image_token_details(cached)),
            );
        }
        if !fields.is_empty() || input.modality_breakdown.is_some() {
            value["input_tokens_details"] = Value::Object(fields);
        }
    }
    if let Some(output) = &usage.output_details
        && let Some(modality) = &output.modality_breakdown
    {
        value["output_tokens_details"] = Value::Object(image_token_details(modality));
    }
    value
}
