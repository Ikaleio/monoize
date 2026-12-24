//! Decisions API of OpenRouter (`POST /v1/decisions`): System One with media in the state.
//!
//! Boxes, several choices and extracted values have no counterpart elsewhere, so only a channel of
//! the same format gets them.

use super::*;
use crate::media::Content;
use crate::urp::Medium;
use serde_json::json;

pub(super) fn decode_request(body: &Map<String, Value>) -> Result<DecisionRequest, String> {
    system_one::refuse_assets(body)?;
    if body.get("questions").is_some_and(Attachment::is_inside) {
        return Err("media inside of a question requires an OpenRouter channel".to_string());
    }
    Ok(DecisionRequest {
        input: match body.get("state") {
            Some(state) => decode_state(state)?,
            None => return Err("missing state".to_string()),
        },
        questions: system_one::decode_questions(body)?,
    })
}

/// A list is evidence like any other JSON, unless one of its items is media.
fn decode_state(state: &Value) -> Result<Vec<InputPart>, String> {
    let is_media = |item: &Value| Attachment::from_part(item).is_some();
    match state {
        Value::Array(items) if items.iter().any(is_media) => {
            items.iter().map(decode_item).collect()
        }
        state => Ok(vec![decode_item(state)?]),
    }
}

fn decode_item(item: &Value) -> Result<InputPart, String> {
    if let Some(attachment) = Attachment::from_part(item) {
        return attachment
            .map(InputPart::Media)
            .map_err(|message| format!("state: {message}"));
    }
    if Attachment::is_inside(item) {
        return Err("media deep inside of the state requires an OpenRouter channel".to_string());
    }
    Ok(match item {
        Value::String(text) => InputPart::Text(text.clone()),
        item => InputPart::Json(item.clone()),
    })
}

pub(super) fn encode_request(request: &DecisionRequest) -> Result<Map<String, Value>, String> {
    let state = match request.input.iter().any(InputPart::is_media) {
        true => request.input.iter().map(encode_item).collect(),
        false => system_one::encode_state(&request.input),
    };
    let mut body = Map::new();
    body.insert("state".to_string(), state);
    body.insert(
        "questions".to_string(),
        system_one::encode_questions(&request.questions)?,
    );
    Ok(body)
}

fn encode_item(part: &InputPart) -> Value {
    let media = match part {
        InputPart::Text(text) => return Value::from(text.as_str()),
        InputPart::Json(value) => return value.clone(),
        InputPart::Media(media) => media,
    };
    match media.medium {
        Medium::Image => {
            let mut image = json!({ "url": media.url() });
            if let Some(detail) = &media.detail {
                image["detail"] = detail.as_str().into();
            }
            json!({ "type": "image_url", "image_url": image })
        }
        Medium::Audio => {
            let (Content::Inline(data) | Content::Url(data)) = &media.content;
            let audio = json!({ "data": data, "format": media.format() });
            json!({ "type": "input_audio", "input_audio": audio })
        }
        Medium::Video => json!({ "type": "video_url", "video_url": { "url": media.url() } }),
        Medium::Document => json!({ "type": "file", "file": { "file_data": media.url() } }),
    }
}

pub(super) fn encode_response(
    request: &DecisionRequest,
    answers: &[Answer],
    usage: &TokenCounts,
    model: &str,
) -> Result<Value, String> {
    let format = DecisionFormat::OpenrouterDecisions;
    let mut body = system_one::encode_response(format, request, answers, usage, model)?;
    if let Some(cached) = usage.cache_read.filter(|count| *count > 0) {
        body["usage"]["input_tokens_details"] = json!({ "cached_tokens": cached });
    }
    Ok(body)
}
