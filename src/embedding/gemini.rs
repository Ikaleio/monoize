//! `embedContent` and `batchEmbedContents` of Gemini.

use super::*;
use crate::media::Content;
use crate::urp::{Medium, MediumCounts};
use serde_json::{Map, json};

/// `batchEmbedContents` refuses a longer list, while OpenAI takes 2048 inputs.
const MAX_BATCH: usize = 100;

const TASKS: TaskNames = [
    ("RETRIEVAL_QUERY", Task::Query),
    ("RETRIEVAL_DOCUMENT", Task::Document),
    ("CLASSIFICATION", Task::Classification),
    ("CLUSTERING", Task::Clustering),
];

type Count = (&'static str, fn(&MediumCounts) -> Option<u64>);

const COUNTS: [Count; 5] = [
    ("TEXT", |counts| counts.text),
    ("IMAGE", |counts| counts.image),
    ("AUDIO", |counts| counts.audio),
    ("VIDEO", |counts| counts.video),
    ("DOCUMENT", |counts| counts.document),
];

/// ProtoJSON takes a member by either name.
fn member<'a>(object: &'a Value, camel: &str, snake: &str) -> Option<&'a Value> {
    let found = object.get(camel).or_else(|| object.get(snake));
    found.filter(|value| !value.is_null())
}

/// The requests of a batch, or the body itself.
fn entries(body: &Value) -> &[Value] {
    match body.get("requests") {
        Some(Value::Array(requests)) => requests,
        _ => std::slice::from_ref(body),
    }
}

/// Every request can name a model next to the one of the path, which decides on access and price.
pub fn check_model(body: &Value, model: &str) -> Result<(), String> {
    let mut named = entries(body)
        .iter()
        .filter_map(|entry| entry.get("model")?.as_str());
    match named.find(|name| name.strip_prefix("models/").unwrap_or(name) != model) {
        Some(other) => Err(format!("the request names {other}, but the path {model}")),
        None => Ok(()),
    }
}

pub(super) fn set_model(body: &mut Value, model: &str) {
    let name = format!("models/{model}");
    let entries = match body {
        Value::Object(members) if members.contains_key("requests") => {
            match members.get_mut("requests") {
                Some(Value::Array(requests)) => requests.as_mut_slice(),
                _ => return,
            }
        }
        body => std::slice::from_mut(body),
    };
    for named in entries
        .iter_mut()
        .filter_map(|entry| entry.get_mut("model"))
    {
        *named = name.as_str().into();
    }
}

pub(super) fn decode_request(body: &Value) -> Result<EmbeddingRequest, String> {
    let entries = entries(body);
    let first = entries.first().ok_or("requests must not be empty")?;
    let (dimensions, task) = settings(first)?;
    let mut inputs = Vec::with_capacity(entries.len());
    for entry in entries {
        if settings(entry)? != (dimensions, task) {
            return Err("requests with different settings require a Gemini channel".to_owned());
        }
        inputs.push(decode_content(entry)?);
    }
    Ok(EmbeddingRequest {
        inputs,
        is_batch: body.get("requests").is_some(),
        dimensions,
        task,
        wants_base64: false,
    })
}

/// The provider takes the settings next to the content and in an object of their own.
fn settings(entry: &Value) -> Result<(Option<u64>, Option<Task>), String> {
    let config = member(entry, "embedContentConfig", "embed_content_config");
    let setting = |camel, snake| {
        config
            .and_then(|config| member(config, camel, snake))
            .or_else(|| member(entry, camel, snake))
    };
    // `autoTruncate` may be missing: a longer input then fails, and the client learns of it.
    for (camel, snake) in [
        ("title", "title"),
        ("documentOcr", "document_ocr"),
        ("audioTrackExtraction", "audio_track_extraction"),
    ] {
        if setting(camel, snake).is_some() {
            return Err(format!("{camel} requires a Gemini channel"));
        }
    }
    let task = match setting("taskType", "task_type").and_then(Value::as_str) {
        None | Some("TASK_TYPE_UNSPECIFIED") => None,
        Some(name) => Some(
            Task::read(&TASKS, name)
                .ok_or_else(|| format!("the task type {name} requires a Gemini channel"))?,
        ),
    };
    let dimensions = dimensions(setting("outputDimensionality", "output_dimensionality"))?;
    Ok((dimensions, task))
}

fn decode_content(entry: &Value) -> Result<Vec<InputPart>, String> {
    let parts = entry
        .get("content")
        .and_then(|content| content.get("parts"));
    let parts = match parts {
        Some(Value::Array(parts)) if !parts.is_empty() => parts.as_slice(),
        Some(part @ Value::Object(_)) => std::slice::from_ref(part),
        _ => return Err("content.parts must be a non-empty array".to_owned()),
    };
    parts.iter().map(decode_part).collect()
}

fn decode_part(part: &Value) -> Result<InputPart, String> {
    if let Some(Value::String(text)) = part.get("text") {
        return Ok(InputPart::Text(text.clone()));
    }
    let word = |object: &Value, camel, snake| {
        let value = member(object, camel, snake).and_then(Value::as_str);
        value.map(str::to_owned)
    };
    let (named, attachment) = if let Some(blob) = member(part, "inlineData", "inline_data") {
        let media_type = word(blob, "mimeType", "mime_type");
        let data = word(blob, "data", "data").unwrap_or_default();
        let attachment = Attachment::inline(Medium::Document, &data, media_type.clone());
        (media_type, attachment)
    } else if let Some(file) = member(part, "fileData", "file_data") {
        let uri = word(file, "fileUri", "file_uri").unwrap_or_default();
        let attachment = Attachment::at(Medium::Document, &uri);
        (word(file, "mimeType", "mime_type"), attachment)
    } else {
        return Err("a part must hold text or media".to_owned());
    };
    let attachment = attachment.map_err(|message| format!("media {message}"))?;
    let media_type = named.or(attachment.media_type);
    Ok(InputPart::Media(Attachment {
        medium: medium_of(media_type.as_deref()),
        media_type,
        ..attachment
    }))
}

fn medium_of(media_type: Option<&str>) -> Medium {
    match media_type.and_then(|name| name.split('/').next()) {
        Some("image") => Medium::Image,
        Some("audio") => Medium::Audio,
        Some("video") => Medium::Video,
        _ => Medium::Document,
    }
}

pub(super) fn encode_request(request: &EmbeddingRequest) -> Result<Vec<Value>, String> {
    let mut config = Map::new();
    if let Some(dimensions) = request.dimensions {
        config.insert("outputDimensionality".to_owned(), dimensions.into());
    }
    if let Some(task) = request.task {
        config.insert("taskType".to_owned(), task.write(&TASKS).into());
    }
    let mut entries = Vec::with_capacity(request.inputs.len());
    for input in &request.inputs {
        let parts = input.iter().map(encode_part);
        let parts = parts.collect::<Result<Vec<_>, _>>()?;
        let mut entry = json!({ "model": null, "content": { "parts": parts } });
        if !config.is_empty() {
            entry["embedContentConfig"] = Value::Object(config.clone());
        }
        entries.push(entry);
    }
    if !request.is_batch {
        return Ok(entries);
    }
    let mut bodies = Vec::with_capacity(entries.len().div_ceil(MAX_BATCH));
    let mut entries = entries.into_iter().peekable();
    while entries.peek().is_some() {
        let batch: Vec<Value> = entries.by_ref().take(MAX_BATCH).collect();
        bodies.push(json!({ "requests": batch }));
    }
    Ok(bodies)
}

fn encode_part(part: &InputPart) -> Result<Value, String> {
    let attachment = match part {
        InputPart::Text(text) => return Ok(json!({ "text": text })),
        InputPart::Media(attachment) => attachment,
    };
    let media_type = attachment
        .media_type
        .as_deref()
        .ok_or("the media type of an input is unknown")?;
    Ok(match &attachment.content {
        Content::Inline(data) => {
            json!({ "inlineData": { "mimeType": media_type, "data": data } })
        }
        Content::Url(url) => json!({ "fileData": { "mimeType": media_type, "fileUri": url } }),
    })
}

pub(super) fn join_answers(answers: Vec<Value>) -> Value {
    let mut embeddings = Vec::new();
    // Without the count of every part, the sum would look complete.
    let mut tokens = Some(0);
    let mut details: Vec<Value> = Vec::new();
    for mut answer in answers {
        if let Value::Array(more) = take(&mut answer, "embeddings") {
            embeddings.extend(more);
        }
        let mut usage = take(&mut answer, "usageMetadata");
        let count = usage["promptTokenCount"].as_u64();
        tokens = tokens
            .zip(count)
            .map(|(sum, count): (u64, u64)| sum + count);
        if let Value::Array(more) = take(&mut usage, "promptTokenDetails") {
            details.extend(more);
        }
    }
    let mut joined = json!({ "embeddings": embeddings });
    if let Some(tokens) = tokens {
        joined["usageMetadata"] = json!({ "promptTokenCount": tokens });
        if !details.is_empty() {
            joined["usageMetadata"]["promptTokenDetails"] = details.into();
        }
    }
    joined
}

pub(super) fn decode_answer(mut body: Value) -> Result<Vec<Vector>, String> {
    let rows = match take(&mut body, "embeddings") {
        Value::Array(rows) => rows,
        Value::Null => vec![take(&mut body, "embedding")],
        _ => return Err("embeddings must be an array".to_owned()),
    };
    let vectors = rows
        .into_iter()
        .map(|mut row| match take(&mut row, "values") {
            Value::Array(numbers) => Ok(Vector::Numbers(numbers)),
            _ => Err("an embedding has no values".to_owned()),
        });
    vectors.collect()
}

pub(super) fn encode_answer(
    request: &EmbeddingRequest,
    vectors: Vec<Vector>,
    usage: Option<&TokenCounts>,
) -> Result<Value, String> {
    let mut rows = Vec::with_capacity(vectors.len());
    for vector in vectors {
        rows.push(json!({ "values": vector.into_numbers()? }));
    }
    let mut body = match request.is_batch {
        true => json!({ "embeddings": rows }),
        false => json!({ "embedding": rows.pop() }),
    };
    if let Some(tokens) = usage.and_then(|usage| usage.input) {
        body["usageMetadata"] = json!({ "promptTokenCount": tokens });
    }
    if let Some(media) = usage.and_then(|usage| usage.input_by_medium.as_ref()) {
        let details = COUNTS.into_iter().filter_map(|(modality, count)| {
            let count = count(media).filter(|count| *count > 0)?;
            Some(json!({ "modality": modality, "tokenCount": count }))
        });
        body["usageMetadata"]["promptTokenDetails"] = details.collect();
    }
    Ok(body)
}
