//! Google Gemini Decisions wire format (`POST /v1beta/decisions`).

use super::*;
use crate::urp::media::parse_data_url;

pub(super) fn validate_shape(body: &Map<String, Value>) -> Result<(), String> {
    match body.get("input") {
        Some(Value::String(_) | Value::Object(_)) => {}
        Some(Value::Array(items)) if !items.is_empty() => {}
        Some(Value::Array(_)) => return Err("input array must be non-empty".to_string()),
        Some(_) => return Err("input must be a string, object, or array".to_string()),
        None => return Err("missing input".to_string()),
    }
    match body.get("questions") {
        Some(Value::Object(questions)) if !questions.is_empty() => Ok(()),
        _ => Err("questions must be a non-empty object".to_string()),
    }
}

pub(super) fn decode_request(body: &Map<String, Value>) -> Result<DecisionRequest, String> {
    let input = match body.get("input") {
        Some(Value::String(text)) => DecisionInput::Text(text.clone()),
        Some(Value::Object(block)) => DecisionInput::Parts(vec![decode_block("input", block)?]),
        Some(Value::Array(items)) if !items.is_empty() => {
            let parts = items
                .iter()
                .enumerate()
                .map(|(index, item)| decode_input_item(&format!("input[{index}]"), item))
                .collect::<Result<Vec<_>, _>>()?;
            DecisionInput::Parts(parts)
        }
        _ => return Err("input must be a string, object, or non-empty array".to_string()),
    };
    let Some(Value::Object(entries)) = body.get("questions") else {
        return Err("questions must be a non-empty object".to_string());
    };
    let questions = entries
        .iter()
        .map(|(key, question)| decode_question(key, question))
        .collect::<Result<_, _>>()?;
    Ok(DecisionRequest { input, questions })
}

fn decode_input_item(path: &str, value: &Value) -> Result<InputPart, String> {
    match value {
        Value::String(text) => Ok(InputPart::Text(text.clone())),
        Value::Object(block) => decode_block(path, block),
        _ => Err(format!("{path} must be a string or content block object")),
    }
}

fn decode_block(path: &str, block: &Map<String, Value>) -> Result<InputPart, String> {
    match block.get("type").and_then(Value::as_str) {
        Some("text") => {
            let text = block
                .get("text")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{path}.text must be a string"))?;
            Ok(InputPart::Text(text.to_string()))
        }
        Some("image") => {
            let detail = block
                .get("resolution")
                .and_then(Value::as_str)
                .map(str::to_string);
            if let Some(data) = block.get("data").and_then(Value::as_str) {
                let mime = block
                    .get("mime_type")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("{path}.mime_type must be a string"))?;
                return Ok(InputPart::Image {
                    image_url: format!("data:{mime};base64,{data}"),
                    detail,
                });
            }
            let image_url = block
                .get("uri")
                .or_else(|| block.get("url"))
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{path} must include data+mime_type or uri"))?;
            Ok(InputPart::Image {
                image_url: image_url.to_string(),
                detail,
            })
        }
        Some(other) => Err(format!(
            "{path}.type {other} requires a native gemini channel"
        )),
        None => Err(format!("{path}.type is required")),
    }
}

fn decode_instructions(path: &str, value: &Value) -> Result<Value, String> {
    match value {
        Value::String(s) => Ok(Value::String(s.clone())),
        Value::Object(block) => match block.get("type").and_then(Value::as_str) {
            Some("text") => block
                .get("text")
                .and_then(Value::as_str)
                .map(|s| Value::String(s.to_string()))
                .ok_or_else(|| format!("{path}.instructions.text must be a string")),
            _ => Err(format!("{path}.instructions must contain text blocks only")),
        },
        Value::Array(items) => {
            let mut out = String::new();
            for (index, item) in items.iter().enumerate() {
                match item {
                    Value::String(s) => out.push_str(s),
                    Value::Object(block)
                        if block.get("type").and_then(Value::as_str) == Some("text") =>
                    {
                        let s = block.get("text").and_then(Value::as_str).ok_or_else(|| {
                            format!("{path}.instructions[{index}].text must be a string")
                        })?;
                        out.push_str(s);
                    }
                    _ => {
                        return Err(format!("{path}.instructions[{index}] must be a text block"));
                    }
                }
            }
            Ok(Value::String(out))
        }
        _ => Err(format!(
            "{path}.instructions must be a string or text block(s)"
        )),
    }
}

fn decode_question(key: &str, value: &Value) -> Result<Question, String> {
    let path = format!("questions.{key}");
    let question = value
        .as_object()
        .ok_or_else(|| format!("{path} must be an object"))?;
    let raw_instructions = question
        .get("instructions")
        .ok_or_else(|| format!("{path}.instructions is required"))?;
    let instructions = decode_instructions(&path, raw_instructions)?;
    let kind = match question.get("type").and_then(Value::as_str) {
        Some("noul") => {
            let criteria = match question.get("criteria") {
                None | Some(Value::Null) => None,
                Some(Value::Object(criteria)) => Some(criteria),
                Some(_) => return Err(format!("{path}.criteria must be an object")),
            };
            let when_true = criteria
                .and_then(|c| c.get("true_description").or_else(|| c.get("true")))
                .cloned();
            let when_false = criteria
                .and_then(|c| c.get("false_description").or_else(|| c.get("false")))
                .cloned();
            QuestionKind::Binary {
                when_true,
                when_false,
            }
        }
        Some("choice") => decode_choice_kind(&path, question.get("criteria"))?,
        Some("score") => decode_score_kind(&path, question.get("criteria"))?,
        _ => return Err(format!("{path}.type must be noul, choice, or score")),
    };
    Ok(Question {
        name: Some(key.to_string()),
        instructions,
        kind,
    })
}

fn decode_choice_kind(path: &str, criteria: Option<&Value>) -> Result<QuestionKind, String> {
    match criteria {
        Some(Value::Object(map)) if !map.is_empty() => Ok(QuestionKind::Choice(
            map.iter()
                .map(|(option, desc)| ChoiceOption {
                    value: ChoiceValue::Text(option.clone()),
                    description: (!desc.is_null() && desc.as_str() != Some(""))
                        .then(|| desc.clone()),
                })
                .collect(),
        )),
        Some(Value::Array(items)) if !items.is_empty() => {
            let options = items
                .iter()
                .enumerate()
                .map(|(index, item)| {
                    let s = item
                        .as_str()
                        .ok_or_else(|| format!("{path}.criteria[{index}] must be a string"))?;
                    Ok(ChoiceOption {
                        value: ChoiceValue::Text(s.to_string()),
                        description: None,
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            Ok(QuestionKind::Choice(options))
        }
        _ => Err(format!(
            "{path}.criteria must be a non-empty object or array"
        )),
    }
}

fn decode_score_kind(path: &str, criteria: Option<&Value>) -> Result<QuestionKind, String> {
    let Some(Value::Array(levels)) = criteria else {
        return Err(format!("{path}.criteria must be an array"));
    };
    if levels.is_empty() {
        return Err(format!("{path}.criteria must be non-empty"));
    }
    let parsed = levels
        .iter()
        .map(|entry| {
            if let Some(obj) = entry.as_object() {
                ScoreLevel {
                    label: obj
                        .get("label")
                        .cloned()
                        .unwrap_or(Value::String(String::new())),
                    description: obj
                        .get("description")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                }
            } else {
                ScoreLevel {
                    label: entry.clone(),
                    description: None,
                }
            }
        })
        .collect();
    Ok(QuestionKind::Score(parsed))
}

pub(super) fn encode_request(request: &DecisionRequest) -> Result<Map<String, Value>, String> {
    let input = match &request.input {
        DecisionInput::Text(s) => Value::String(s.clone()),
        DecisionInput::Structured(value) => Value::String(value.to_string()),
        DecisionInput::Parts(parts) => Value::Array(
            parts
                .iter()
                .map(encode_input_part)
                .collect::<Result<Vec<_>, _>>()?,
        ),
    };
    let keys = system_one_keys(&request.questions)?;
    let mut questions = Map::new();
    for (key, question) in keys.into_iter().zip(&request.questions) {
        questions.insert(key, encode_question(question)?);
    }
    let mut body = Map::new();
    body.insert("input".to_string(), input);
    body.insert("questions".to_string(), Value::Object(questions));
    Ok(body)
}

fn encode_input_part(part: &InputPart) -> Result<Value, String> {
    match part {
        InputPart::Text(s) => Ok(serde_json::json!({ "type": "text", "text": s })),
        InputPart::Image { image_url, detail } => {
            let mut out = Map::new();
            out.insert("type".to_string(), Value::from("image"));
            if let Some((mime, data)) = parse_data_url(image_url) {
                out.insert("mime_type".to_string(), Value::from(mime));
                out.insert("data".to_string(), Value::from(data));
            } else {
                out.insert("uri".to_string(), Value::from(image_url.as_str()));
            }
            if let Some(res) = detail
                .as_deref()
                .filter(|r| matches!(*r, "low" | "medium" | "high" | "ultra_high"))
            {
                out.insert("resolution".to_string(), Value::from(res));
            }
            Ok(Value::Object(out))
        }
    }
}

fn encode_question(question: &Question) -> Result<Value, String> {
    let mut out = Map::new();
    out.insert(
        "instructions".to_string(),
        Value::String(text(&question.instructions)),
    );
    match &question.kind {
        QuestionKind::Binary {
            when_true,
            when_false,
        } => {
            out.insert("type".to_string(), Value::from("noul"));
            let mut criteria = Map::new();
            if let Some(value) = when_true {
                criteria.insert("true_description".to_string(), Value::String(text(value)));
            }
            if let Some(value) = when_false {
                criteria.insert("false_description".to_string(), Value::String(text(value)));
            }
            if !criteria.is_empty() {
                out.insert("criteria".to_string(), Value::Object(criteria));
            }
        }
        QuestionKind::Choice(options) => {
            out.insert("type".to_string(), Value::from("choice"));
            let mut criteria = Map::new();
            for option in options {
                let key = option.value.key();
                let desc = option.description.as_ref().map(text).unwrap_or_default();
                if criteria.insert(key.clone(), Value::String(desc)).is_some() {
                    return Err(format!("duplicate choice value: {key}"));
                }
            }
            out.insert("criteria".to_string(), Value::Object(criteria));
        }
        QuestionKind::Score(levels) => {
            out.insert("type".to_string(), Value::from("score"));
            let criteria = levels
                .iter()
                .map(|level| {
                    let label = text(&level.label);
                    Value::String(match &level.description {
                        Some(description) => format!("{label}: {description}"),
                        None => label,
                    })
                })
                .collect();
            out.insert("criteria".to_string(), Value::Array(criteria));
        }
    }
    Ok(Value::Object(out))
}

pub(super) fn decode_answers(
    request: &DecisionRequest,
    body: &Value,
) -> Result<Vec<Answer>, String> {
    decode_keyed_answers(request, body)
}

pub(super) fn encode_response(
    request: &DecisionRequest,
    answers: &[Answer],
    usage: &DecisionUsage,
    _model: &str,
) -> Result<Value, String> {
    let encoded = encode_keyed_answers(request, answers, true)?;
    let total_tokens = usage.input_tokens.saturating_add(usage.output_tokens);
    Ok(serde_json::json!({
        "answers": encoded,
        "usage": {
            "total_input_tokens": usage.input_tokens,
            "input_tokens_by_modality": [{ "modality": "text", "tokens": usage.input_tokens }],
            "total_output_tokens": usage.output_tokens,
            "total_tokens": total_tokens,
        },
    }))
}
