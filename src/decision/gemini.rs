//! Decisions API of Gemini (`POST /v1beta/decisions`).

use super::*;
use crate::media::Content;
use crate::urp::{Medium, MediumCounts};
use serde_json::json;

const MEDIA: [(&str, Medium); 4] = [
    ("image", Medium::Image),
    ("audio", Medium::Audio),
    ("video", Medium::Video),
    ("document", Medium::Document),
];

/// Detail levels of OpenAI and the resolutions that stand for them.
const RESOLUTIONS: [(&str, &str); 3] =
    [("low", "low"), ("high", "high"), ("original", "ultra_high")];

type Count = (&'static str, fn(&MediumCounts) -> Option<u64>);

const COUNTS: [Count; 5] = [
    ("text", |counts| counts.text),
    ("image", |counts| counts.image),
    ("audio", |counts| counts.audio),
    ("video", |counts| counts.video),
    ("document", |counts| counts.document),
];

/// The model never sees a key, so a name that the provider refuses can have another one.
pub(super) fn keys(questions: &[Question]) -> Result<Vec<String>, String> {
    question_keys_where(questions, |name| {
        let allowed = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-');
        (1..=64).contains(&name.len()) && name.bytes().all(allowed)
    })
}

pub(super) fn decode_request(body: &Map<String, Value>) -> Result<DecisionRequest, String> {
    let input = body.get("input").ok_or("missing input")?;
    let entries = match body.get("questions") {
        Some(Value::Object(entries)) if !entries.is_empty() => entries,
        _ => return Err("questions must be a non-empty object".to_string()),
    };
    let questions = entries
        .iter()
        .map(|(key, question)| decode_question(key, question))
        .collect::<Result<_, _>>()?;
    Ok(DecisionRequest {
        input: decode_content("input", input)?,
        questions,
    })
}

/// Reads a text, a block or a list of blocks.
fn decode_content(path: &str, content: &Value) -> Result<Vec<InputPart>, String> {
    let blocks = match content {
        Value::String(text) => return Ok(vec![InputPart::Text(text.clone())]),
        Value::Array(blocks) if !blocks.is_empty() => blocks.as_slice(),
        Value::Object(_) => std::slice::from_ref(content),
        _ => return Err(format!("{path} must be a text or a list of blocks")),
    };
    let mut parts: Vec<InputPart> = Vec::with_capacity(blocks.len());
    for (index, block) in blocks.iter().enumerate() {
        let part = decode_block(block).map_err(|message| format!("{path}[{index}]: {message}"))?;
        match (part, parts.last_mut()) {
            // The provider joins neighboring texts without a separator.
            (InputPart::Text(more), Some(InputPart::Text(text))) => text.push_str(&more),
            (part, _) => parts.push(part),
        }
    }
    Ok(parts)
}

fn decode_block(block: &Value) -> Result<InputPart, String> {
    let member = |name: &str| block.get(name).and_then(Value::as_str);
    let kind = member("type").unwrap_or_default();
    if let ("text", Some(text)) = (kind, member("text")) {
        return Ok(InputPart::Text(text.to_string()));
    }
    let (_, medium) = MEDIA
        .into_iter()
        .find(|(name, _)| *name == kind)
        .ok_or("the block must be a text, image, audio, video, or document")?;
    if !matches!(
        block.get("processing").map(Value::as_str),
        None | Some(Some("auto" | "static"))
    ) {
        return Err("processing options require a Gemini channel".to_string());
    }
    let media_type = member("mime_type").map(str::to_string);
    let media = match (member("data"), member("uri")) {
        (Some(data), None) => Attachment::inline(medium, data, media_type.clone()),
        (None, Some(uri)) => Attachment::at(medium, uri),
        _ => Err("must have either data or a uri"),
    }?;
    let resolution = member("resolution");
    let detail = RESOLUTIONS
        .into_iter()
        .find(|(_, name)| Some(*name) == resolution);
    Ok(InputPart::Media(Attachment {
        media_type: media_type.or(media.media_type),
        detail: detail.map(|(detail, _)| detail.to_string()),
        ..media
    }))
}

fn decode_question(key: &str, question: &Value) -> Result<Question, String> {
    let path = format!("questions.{key}");
    let instructions = question
        .get("instructions")
        .ok_or_else(|| format!("{path}.instructions is required"))?;
    let instructions = decode_content(&format!("{path}.instructions"), instructions)?;
    let [InputPart::Text(instructions)] = instructions.as_slice() else {
        return Err(format!("{path}.instructions must be a text"));
    };
    let criteria = question.get("criteria").filter(|value| !value.is_null());
    let kind = match (question.get("type").and_then(Value::as_str), criteria) {
        (Some("noul"), criteria) => {
            let side = |name: &str| {
                criteria?
                    .get(name)
                    .filter(|value| !value.is_null())
                    .cloned()
            };
            QuestionKind::Binary {
                when_true: side("true_description"),
                when_false: side("false_description"),
            }
        }
        (Some("choice"), Some(Value::Object(options))) => {
            let options = options.iter().map(|(option, description)| ChoiceOption {
                value: ChoiceValue::Text(option.clone()),
                description: (*description != "").then(|| description.clone()),
            });
            QuestionKind::Choice(options.collect())
        }
        (Some("score"), Some(Value::Array(levels))) => {
            let levels = levels.iter().map(|label| ScoreLevel {
                label: label.clone(),
                description: None,
            });
            QuestionKind::Score(levels.collect())
        }
        (Some("choice"), _) => return Err(format!("{path}.criteria must be an object")),
        (Some("score"), _) => return Err(format!("{path}.criteria must be an array")),
        _ => return Err(format!("{path}.type must be noul, choice, or score")),
    };
    Ok(Question {
        name: Some(key.to_string()),
        instructions: Value::from(instructions.as_str()),
        kind,
    })
}

pub(super) fn encode_request(request: &DecisionRequest) -> Result<Map<String, Value>, String> {
    let input = match request.input.iter().any(InputPart::is_media) {
        true => encode_blocks(&request.input)?,
        false => Value::String(joined_text(&request.input)),
    };
    let mut questions = Map::new();
    for (key, question) in keys(&request.questions)?
        .into_iter()
        .zip(&request.questions)
    {
        questions.insert(key, encode_question(question)?);
    }
    let mut body = Map::new();
    body.insert("input".to_string(), input);
    body.insert("questions".to_string(), Value::Object(questions));
    Ok(body)
}

/// Neighboring texts share a block, because the provider would run them together.
fn encode_blocks(input: &[InputPart]) -> Result<Value, String> {
    let runs = input.chunk_by(|left, right| !left.is_media() && !right.is_media());
    let blocks = runs.map(|run| match run {
        [InputPart::Media(media)] => encode_media(media),
        words => Ok(json!({ "type": "text", "text": joined_text(words) })),
    });
    blocks.collect()
}

fn encode_media(media: &Attachment) -> Result<Value, String> {
    let kind = MEDIA
        .into_iter()
        .find(|(_, medium)| *medium == media.medium);
    let (kind, _) = kind.expect("every medium has a block");
    let media_type = media.media_type.as_deref();
    let media_type = media_type.ok_or("Gemini needs the media type of every file")?;
    let mut block = json!({ "type": kind, "mime_type": media_type });
    match &media.content {
        Content::Inline(data) => block["data"] = data.as_str().into(),
        Content::Url(uri) => block["uri"] = uri.as_str().into(),
    }
    let detail = media.detail.as_deref();
    let resolution = RESOLUTIONS
        .into_iter()
        .find(|(name, _)| Some(*name) == detail);
    if let Some((_, resolution)) = resolution {
        block["resolution"] = resolution.into();
    }
    Ok(block)
}

fn encode_question(question: &Question) -> Result<Value, String> {
    let instructions = text(&question.instructions);
    Ok(match &question.kind {
        QuestionKind::Binary {
            when_true,
            when_false,
        } => {
            let sides = [
                ("true_description", when_true),
                ("false_description", when_false),
            ];
            let sides = sides.into_iter().filter_map(|(name, side)| {
                let side = side.as_ref().filter(|value| !value.is_null())?;
                Some((name.to_string(), Value::String(text(side))))
            });
            let criteria: Map<String, Value> = sides.collect();
            let mut out = json!({ "type": "noul", "instructions": instructions });
            if !criteria.is_empty() {
                out["criteria"] = Value::Object(criteria);
            }
            out
        }
        QuestionKind::Choice(options) => {
            let describe =
                |value: Option<&Value>| Value::String(value.map(text).unwrap_or_default());
            json!({
                "type": "choice",
                "instructions": instructions,
                "criteria": system_one::encode_options(options, describe)?,
            })
        }
        QuestionKind::Score(levels) => json!({
            "type": "score",
            "instructions": instructions,
            "criteria": system_one::encode_levels(levels),
        }),
    })
}

/// The code and the message of a prompt that the provider refused with a success status. No
/// question has an answer then.
pub fn blocked_prompt(body: &Value) -> Option<(&str, &str)> {
    let feedback = body.get("prompt_feedback")?;
    let reason = feedback.get("block_reason")?.as_str()?;
    let message = feedback.get("block_reason_message").and_then(Value::as_str);
    Some((reason, message.unwrap_or("the prompt was blocked")))
}

pub(super) fn encode_response(
    request: &DecisionRequest,
    answers: &[Answer],
    usage: &TokenCounts,
) -> Result<Value, String> {
    if answers.contains(&Answer::Refusal) {
        return Err("the provider refused a question, which Gemini has no answer for".to_string());
    }
    let input = usage.input.unwrap_or(0);
    let output = usage.output.unwrap_or(0);
    let mut counts = json!({
        "total_input_tokens": input,
        "total_output_tokens": output,
        "total_tokens": input + output,
    });
    if let Some(cached) = usage.cache_read.filter(|count| *count > 0) {
        counts["total_cached_tokens"] = cached.into();
    }
    // Without media, every token is text. Otherwise only the upstream can tell.
    let only_text = MediumCounts {
        text: Some(input),
        ..MediumCounts::default()
    };
    let has_media = request.input.iter().any(InputPart::is_media);
    let media = usage.input_by_medium.as_ref();
    if let Some(media) = media.or((!has_media).then_some(&only_text)) {
        let counted = COUNTS.into_iter().filter_map(|(modality, count)| {
            let tokens = count(media).filter(|tokens| *tokens > 0)?;
            Some(json!({ "modality": modality, "tokens": tokens }))
        });
        counts["input_tokens_by_modality"] = counted.collect();
    }
    let format = DecisionFormat::Gemini;
    Ok(json!({
        "answers": system_one::encode_answers(format, &request.questions, answers)?,
        "usage": counts,
    }))
}
