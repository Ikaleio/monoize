//! System One wire format (TypeSafe `POST /v1/systemone`).

use super::*;
use crate::urp::media::{infer_mime, parse_data_url, validate_base64};

pub(super) fn validate_shape(body: &Map<String, Value>) -> Result<(), String> {
    match body.get("state") {
        Some(Value::String(_) | Value::Object(_) | Value::Array(_)) => {}
        Some(_) => return Err("state must be a string, object, or array".to_string()),
        None => return Err("missing state".to_string()),
    }
    match body.get("questions") {
        Some(Value::Object(questions)) if !questions.is_empty() => Ok(()),
        _ => Err("questions must be a non-empty object".to_string()),
    }
}

pub(super) fn decode_request(body: &Map<String, Value>) -> Result<DecisionRequest, String> {
    if body
        .get("assets")
        .is_some_and(|assets| !assets.is_null() && !assets.as_object().is_some_and(Map::is_empty))
    {
        return Err("System One assets require a native system_one channel".to_string());
    }
    let state = match body.get("state") {
        Some(state @ (Value::String(_) | Value::Object(_) | Value::Array(_))) => state,
        _ => return Err("state must be a string, object, or array".to_string()),
    };
    let input = match body.get("images") {
        None | Some(Value::Null) => decode_state(state),
        Some(Value::Array(images)) if images.is_empty() => decode_state(state),
        Some(Value::Array(images)) => {
            let mut parts = Vec::with_capacity(images.len() + 1);
            parts.push(InputPart::Text(text(state)));
            for (index, image) in images.iter().enumerate() {
                let data = image
                    .as_str()
                    .ok_or_else(|| format!("images[{index}] must be a Base64 string"))?;
                let mime = infer_mime(data, None);
                if !supported_image_type(&mime) {
                    return Err(format!(
                        "images[{index}] must contain a Base64 PNG, JPEG, or WebP image"
                    ));
                }
                validate_base64(data).map_err(|message| format!("images[{index}]: {message}"))?;
                parts.push(InputPart::Image {
                    image_url: format!("data:{mime};base64,{data}"),
                    detail: None,
                });
            }
            DecisionInput::Parts(parts)
        }
        Some(_) => return Err("images must be an array of Base64 strings".to_string()),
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

fn decode_state(state: &Value) -> DecisionInput {
    match state {
        Value::String(text) => DecisionInput::Text(text.clone()),
        value => DecisionInput::Structured(value.clone()),
    }
}

fn supported_image_type(mime: &str) -> bool {
    matches!(mime, "image/png" | "image/jpeg" | "image/webp")
}

fn decode_question(key: &str, value: &Value) -> Result<Question, String> {
    let path = format!("questions.{key}");
    let question = value
        .as_object()
        .ok_or_else(|| format!("{path} must be an object"))?;
    let instructions = question
        .get("instructions")
        .cloned()
        .ok_or_else(|| format!("{path}.instructions is required"))?;
    let kind = match question.get("type").and_then(Value::as_str) {
        Some("noul") => {
            let criteria = match question.get("criteria") {
                None | Some(Value::Null) => None,
                Some(Value::Object(criteria)) => Some(criteria),
                Some(_) => return Err(format!("{path}.criteria must be an object")),
            };
            QuestionKind::Binary {
                when_true: criteria.and_then(|criteria| criteria.get("true")).cloned(),
                when_false: criteria.and_then(|criteria| criteria.get("false")).cloned(),
            }
        }
        Some("choice") => {
            let Some(Value::Object(criteria)) = question.get("criteria") else {
                return Err(format!("{path}.criteria must be an object"));
            };
            QuestionKind::Choice(
                criteria
                    .iter()
                    .map(|(option, description)| ChoiceOption {
                        value: ChoiceValue::Text(option.clone()),
                        description: (!description.is_null()).then(|| description.clone()),
                    })
                    .collect(),
            )
        }
        Some("score") => {
            let Some(Value::Array(levels)) = question.get("criteria") else {
                return Err(format!("{path}.criteria must be an array"));
            };
            QuestionKind::Score(
                levels
                    .iter()
                    .map(|label| ScoreLevel {
                        label: label.clone(),
                        description: None,
                    })
                    .collect(),
            )
        }
        _ => return Err(format!("{path}.type must be noul, choice, or score")),
    };
    Ok(Question {
        name: Some(key.to_string()),
        instructions,
        kind,
    })
}

pub(super) fn encode_request(request: &DecisionRequest) -> Result<Map<String, Value>, String> {
    let mut images = Vec::new();
    let state = match &request.input {
        DecisionInput::Text(text) => Value::String(text.clone()),
        DecisionInput::Structured(value) => value.clone(),
        DecisionInput::Parts(parts) => {
            let mut texts = Vec::new();
            for part in parts {
                match part {
                    InputPart::Text(text) => texts.push(text.as_str()),
                    InputPart::Image { image_url, .. } => {
                        let (_, data) = parse_data_url(image_url)
                            .filter(|(mime, data)| supported_image_type(mime) && !data.is_empty())
                            .ok_or("System One image conversion requires a Base64 PNG, JPEG, or WebP data URL")?;
                        validate_base64(data)?;
                        images.push(Value::String(data.to_string()));
                    }
                }
            }
            Value::String(texts.join("\n\n"))
        }
    };
    let keys = system_one_keys(&request.questions)?;
    let mut questions = Map::new();
    for (key, question) in keys.into_iter().zip(&request.questions) {
        questions.insert(key, encode_question(question)?);
    }
    let mut body = Map::new();
    body.insert("state".to_string(), state);
    if !images.is_empty() {
        body.insert("images".to_string(), Value::Array(images));
    }
    body.insert("questions".to_string(), Value::Object(questions));
    Ok(body)
}

fn encode_question(question: &Question) -> Result<Value, String> {
    let mut out = Map::new();
    out.insert("instructions".to_string(), question.instructions.clone());
    match &question.kind {
        QuestionKind::Binary {
            when_true,
            when_false,
        } => {
            out.insert("type".to_string(), Value::from("noul"));
            let mut criteria = Map::new();
            if let Some(value) = when_true {
                criteria.insert("true".to_string(), value.clone());
            }
            if let Some(value) = when_false {
                criteria.insert("false".to_string(), value.clone());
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
                let description = option.description.clone().unwrap_or(Value::Null);
                if criteria.insert(key.clone(), description).is_some() {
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
    model: &str,
) -> Result<Value, String> {
    let encoded = encode_keyed_answers(request, answers, false)?;
    Ok(serde_json::json!({
        "model": model,
        "answers": encoded,
        "usage": {
            "input_tokens": usage.input_tokens,
            "output_tokens": usage.output_tokens,
        },
    }))
}
