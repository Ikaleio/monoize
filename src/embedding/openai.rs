//! `POST /v1/embeddings` of OpenAI, and what OpenRouter added to it.

use super::*;
use crate::urp::{Medium, MediumCounts};
use serde_json::json;

const TASKS: TaskNames = [
    ("search_query", Task::Query),
    ("search_document", Task::Document),
    ("classification", Task::Classification),
    ("clustering", Task::Clustering),
];

type Count = (&'static str, fn(&MediumCounts) -> Option<u64>);

const COUNTS: [Count; 5] = [
    ("text_tokens", |counts| counts.text),
    ("image_tokens", |counts| counts.image),
    ("audio_tokens", |counts| counts.audio),
    ("video_tokens", |counts| counts.video),
    ("file_tokens", |counts| counts.document),
];

pub(super) fn decode_request(body: &Value) -> Result<EmbeddingRequest, String> {
    let (inputs, is_batch) = match body.get("input") {
        Some(Value::String(text)) => (vec![vec![InputPart::Text(text.clone())]], false),
        Some(Value::Array(items)) if !items.is_empty() => {
            let inputs = items.iter().map(decode_input).collect::<Result<_, _>>()?;
            (inputs, true)
        }
        Some(_) => return Err("input must be a string or a non-empty array".to_owned()),
        None => return Err("missing input".to_owned()),
    };
    let wants_base64 = match body.get("encoding_format").and_then(Value::as_str) {
        None | Some("float") => false,
        Some("base64") => true,
        Some(_) => return Err("encoding_format must be 'float' or 'base64'".to_owned()),
    };
    let task = match body.get("input_type").and_then(Value::as_str) {
        None => None,
        Some(name) => Some(
            Task::read(&TASKS, name)
                .ok_or_else(|| format!("input_type {name} has no counterpart in Gemini"))?,
        ),
    };
    Ok(EmbeddingRequest {
        inputs,
        is_batch,
        dimensions: dimensions(body.get("dimensions"))?,
        task,
        wants_base64,
    })
}

fn decode_input(item: &Value) -> Result<Vec<InputPart>, String> {
    let parts = match item {
        Value::String(text) => return Ok(vec![InputPart::Text(text.clone())]),
        Value::Number(_) => return Err("token IDs require an OpenAI channel".to_owned()),
        Value::Array(_) => {
            return Err("token IDs and grouped chunks require an OpenAI channel".to_owned());
        }
        item => item.get("content").and_then(Value::as_array),
    };
    let parts = parts
        .filter(|parts| !parts.is_empty())
        .ok_or("an input must be a string or an object with content")?;
    parts.iter().map(decode_part).collect()
}

fn decode_part(part: &Value) -> Result<InputPart, String> {
    if let Some(attachment) = Attachment::from_part(part) {
        return attachment.map(InputPart::Media);
    }
    let text = part.get("text").and_then(Value::as_str);
    text.filter(|_| part["type"] == "text")
        .map(|text| InputPart::Text(text.to_owned()))
        .ok_or_else(|| "an input part must hold text or media".to_owned())
}

/// `extended` allows what only OpenRouter reads. Another provider could ignore the task, and the
/// vector would silently serve another purpose.
pub(super) fn encode_request(request: &EmbeddingRequest, extended: bool) -> Result<Value, String> {
    let texts: Option<Vec<String>> = request.inputs.iter().map(|input| text_of(input)).collect();
    let input = match texts {
        Some(mut texts) if !request.is_batch => Value::from(texts.pop()),
        Some(texts) => Value::from(texts),
        None if extended => request
            .inputs
            .iter()
            .map(|input| encode_input(input))
            .collect(),
        None => return Err("media requires a Gemini or OpenRouter channel".to_owned()),
    };
    let mut body = json!({ "model": null, "input": input });
    if let Some(dimensions) = request.dimensions {
        body["dimensions"] = dimensions.into();
    }
    body["encoding_format"] = "float".into();
    match request.task {
        Some(task) if extended => body["input_type"] = task.write(&TASKS).into(),
        Some(_) => return Err("a task type requires a Gemini or OpenRouter channel".to_owned()),
        None => {}
    }
    Ok(body)
}

fn encode_input(input: &[InputPart]) -> Value {
    let parts: Vec<Value> = input.iter().map(encode_part).collect();
    json!({ "content": parts })
}

fn encode_part(part: &InputPart) -> Value {
    let attachment = match part {
        InputPart::Text(text) => return json!({ "type": "text", "text": text }),
        InputPart::Media(attachment) => attachment,
    };
    let kind = match attachment.medium {
        Medium::Image => {
            return json!({ "type": "image_url", "image_url": { "url": attachment.url() } });
        }
        Medium::Audio => "input_audio",
        Medium::Video => "input_video",
        Medium::Document => "input_file",
    };
    let mut content = json!({ "data": attachment.url() });
    if let Some(format) = attachment.format() {
        content["format"] = format.into();
    }
    json!({ "type": kind, kind: content })
}

pub(super) fn decode_answer(mut body: Value) -> Result<Vec<Vector>, String> {
    let Value::Array(rows) = take(&mut body, "data") else {
        return Err("data must be an array".to_owned());
    };
    let mut vectors: Vec<Option<Vector>> = rows.iter().map(|_| None).collect();
    for (position, mut row) in rows.into_iter().enumerate() {
        // The rows can come in any order. OpenRouter also leaves the index out.
        let index = match &row["index"] {
            Value::Null => Some(position),
            index => index.as_u64().and_then(|index| usize::try_from(index).ok()),
        };
        let place = index.and_then(|index| vectors.get_mut(index));
        let Some(place @ None) = place else {
            return Err(format!("data[{position}].index is wrong"));
        };
        *place = Some(match take(&mut row, "embedding") {
            Value::Array(numbers) => Vector::Numbers(numbers),
            Value::String(data) => Vector::Base64(data),
            _ => return Err(format!("data[{position}].embedding is missing")),
        });
    }
    // As many rows as places, and no place taken twice.
    Ok(vectors.into_iter().flatten().collect())
}

pub(super) fn encode_answer(
    request: &EmbeddingRequest,
    vectors: Vec<Vector>,
    usage: Option<&TokenCounts>,
    model: &str,
) -> Result<Value, String> {
    let mut data = Vec::with_capacity(vectors.len());
    for (index, vector) in vectors.into_iter().enumerate() {
        let embedding = match request.wants_base64 {
            true => vector.into_base64()?,
            false => vector.into_numbers()?,
        };
        data.push(json!({ "object": "embedding", "index": index, "embedding": embedding }));
    }
    let tokens = usage.and_then(|usage| usage.input).unwrap_or(0);
    let mut usage_body = json!({ "prompt_tokens": tokens, "total_tokens": tokens });
    if let Some(media) = usage.and_then(|usage| usage.input_by_medium.as_ref()) {
        let counts = COUNTS.into_iter().filter_map(|(name, count)| {
            let count = count(media)?;
            Some((name.to_owned(), Value::from(count)))
        });
        usage_body["prompt_tokens_details"] = Value::Object(counts.collect());
    }
    Ok(json!({ "object": "list", "model": model, "data": data, "usage": usage_body }))
}
