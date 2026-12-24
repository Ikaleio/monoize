//! System One wire format (TypeSafe `POST /v1/systemone`), and the questions and answers that
//! OpenRouter and Gemini took from it.

use super::*;
use crate::media::Content;
use crate::urp::Medium;

pub(super) fn decode_request(body: &Map<String, Value>) -> Result<DecisionRequest, String> {
    refuse_assets(body)?;
    let mut input = vec![match body.get("state") {
        Some(Value::String(text)) => InputPart::Text(text.clone()),
        Some(state @ (Value::Object(_) | Value::Array(_))) => InputPart::Json(state.clone()),
        _ => return Err("state must be a string, object, or array".to_string()),
    }];
    let images = match body.get("images") {
        None | Some(Value::Null) => &[],
        Some(Value::Array(images)) => images.as_slice(),
        Some(_) => return Err("images must be an array of Base64 strings".to_string()),
    };
    for (index, image) in images.iter().enumerate() {
        let data = image.as_str().unwrap_or_default();
        let image = Attachment::inline(Medium::Image, data, None).ok();
        let image = image.filter(is_supported_image).ok_or_else(|| {
            format!("images[{index}] must contain a Base64 PNG, JPEG, or WebP image")
        })?;
        input.push(InputPart::Media(image));
    }
    Ok(DecisionRequest {
        input,
        questions: decode_questions(body)?,
    })
}

/// The references to an asset can stand anywhere in a text, so only the provider finds them.
pub(super) fn refuse_assets(body: &Map<String, Value>) -> Result<(), String> {
    match body.get("assets") {
        None | Some(Value::Null) => Ok(()),
        Some(Value::Object(assets)) if assets.is_empty() => Ok(()),
        Some(_) => Err("assets require a channel of the same format".to_string()),
    }
}

fn is_supported_image(image: &Attachment) -> bool {
    let media_type = image.media_type.as_deref();
    image.medium == Medium::Image
        && matches!(media_type, Some("image/png" | "image/jpeg" | "image/webp"))
}

pub(super) fn decode_questions(body: &Map<String, Value>) -> Result<Vec<Question>, String> {
    match body.get("questions") {
        Some(Value::Object(entries)) if !entries.is_empty() => entries
            .iter()
            .map(|(key, question)| decode_question(key, question))
            .collect(),
        _ => Err("questions must be a non-empty object".to_string()),
    }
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
        // OpenRouter also takes the name of OpenAI.
        Some("noul" | "predicate") => {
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
    for part in &request.input {
        let InputPart::Media(image) = part else {
            continue;
        };
        match &image.content {
            Content::Inline(data) if is_supported_image(image) => {
                images.push(Value::String(data.clone()));
            }
            _ => return Err("System One reads only Base64 PNG, JPEG, or WebP images".to_string()),
        }
    }
    let mut body = Map::new();
    body.insert("state".to_string(), encode_state(&request.input));
    if !images.is_empty() {
        body.insert("images".to_string(), Value::Array(images));
    }
    body.insert(
        "questions".to_string(),
        encode_questions(&request.questions)?,
    );
    Ok(body)
}

/// Everything but the media. Evidence that a client structured stays so when it stands alone.
pub(super) fn encode_state(input: &[InputPart]) -> Value {
    let mut words = input.iter().filter(|part| !part.is_media());
    match (words.next(), words.next()) {
        (Some(InputPart::Json(value)), None) => value.clone(),
        _ => Value::String(joined_text(input)),
    }
}

pub(super) fn encode_questions(questions: &[Question]) -> Result<Value, String> {
    let keys = question_keys(questions)?;
    let mut entries = Map::new();
    for (key, question) in keys.into_iter().zip(questions) {
        entries.insert(key, encode_question(question)?);
    }
    Ok(Value::Object(entries))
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
            let criteria = encode_options(options, |description| {
                description.cloned().unwrap_or_default()
            })?;
            out.insert("criteria".to_string(), criteria);
        }
        QuestionKind::Score(levels) => {
            out.insert("type".to_string(), Value::from("score"));
            out.insert("criteria".to_string(), encode_levels(levels));
        }
    }
    Ok(Value::Object(out))
}

pub(super) fn encode_options(
    options: &[ChoiceOption],
    describe: impl Fn(Option<&Value>) -> Value,
) -> Result<Value, String> {
    let mut criteria = Map::new();
    for option in options {
        let key = option.value.key();
        let description = describe(option.description.as_ref());
        if criteria.insert(key.clone(), description).is_some() {
            return Err(format!("duplicate choice value: {key}"));
        }
    }
    Ok(Value::Object(criteria))
}

pub(super) fn encode_levels(levels: &[ScoreLevel]) -> Value {
    let levels = levels.iter().map(|level| {
        let label = text(&level.label);
        match &level.description {
            Some(description) => format!("{label}: {description}"),
            None => label,
        }
    });
    levels.collect()
}

/// `keys` are those of the questions in the request to this upstream.
pub(super) fn decode_answers(
    questions: &[Question],
    keys: Vec<String>,
    body: &Value,
) -> Result<Vec<Answer>, String> {
    let answers = body
        .get("answers")
        .and_then(Value::as_object)
        .ok_or("answers must be an object")?;
    keys.iter()
        .zip(questions)
        .map(|(key, question)| {
            let path = format!("answers.{key}");
            let answer = answers
                .get(key)
                .and_then(Value::as_object)
                .ok_or_else(|| format!("{path} is missing"))?;
            decode_answer(&path, question, answer)
        })
        .collect()
}

fn decode_answer(
    path: &str,
    question: &Question,
    answer: &Map<String, Value>,
) -> Result<Answer, String> {
    let answer_type = answer.get("type").and_then(Value::as_str);
    if answer_type == Some("refusal") {
        return Ok(Answer::Refusal);
    }
    let confidence = answer.get("confidence").and_then(Value::as_f64);
    if let (QuestionKind::Binary { .. }, Some("noul")) = (&question.kind, answer_type) {
        return Ok(Answer::Binary {
            probability: number(answer, "noul", path)?,
            confidence,
        });
    }
    // OpenRouter leaves the probabilities out for some models, and nobody can make them up.
    let probabilities = answer
        .get("probabilities")
        .and_then(Value::as_object)
        .ok_or_else(|| format!("{path} has no probabilities"))?;
    let probability_of = |key: &str| {
        let probability = probabilities.get(key).and_then(Value::as_f64);
        probability.unwrap_or(0.0)
    };
    match (&question.kind, answer_type) {
        (QuestionKind::Choice(options), Some("choice")) => {
            let chosen = answer
                .get("choice")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{path}.choice must be a string"))?;
            let index = options
                .iter()
                .position(|option| option.value.key() == chosen)
                .ok_or_else(|| format!("{path}.choice {chosen} is not an option"))?;
            Ok(Answer::Choice {
                index,
                probabilities: options
                    .iter()
                    .map(|option| probability_of(&option.value.key()))
                    .collect(),
                confidence,
            })
        }
        (QuestionKind::Score(levels), Some("score")) => Ok(Answer::Score {
            score: number(answer, "score", path)?,
            probabilities: (0..levels.len())
                .map(|index| probability_of(&index.to_string()))
                .collect(),
            confidence,
        }),
        _ => Err(kind_mismatch(path, answer_type)),
    }
}

pub(super) fn encode_response(
    format: DecisionFormat,
    request: &DecisionRequest,
    answers: &[Answer],
    usage: &TokenCounts,
    model: &str,
) -> Result<Value, String> {
    Ok(serde_json::json!({
        "model": model,
        "answers": encode_answers(format, &request.questions, answers)?,
        "usage": {
            "input_tokens": usage.input.unwrap_or(0),
            "output_tokens": usage.output.unwrap_or(0),
        },
    }))
}

pub(super) fn encode_answers(
    format: DecisionFormat,
    questions: &[Question],
    answers: &[Answer],
) -> Result<Value, String> {
    let keys = question_keys(questions)?;
    let mut encoded = Map::new();
    for ((key, question), answer) in keys.into_iter().zip(questions).zip(answers) {
        let mut entry = encode_answer(question, answer);
        if let Some(confidence) = format.confidence(answer) {
            entry.insert("confidence".to_string(), Value::from(confidence));
        }
        encoded.insert(key, Value::Object(entry));
    }
    Ok(Value::Object(encoded))
}

fn encode_answer(question: &Question, answer: &Answer) -> Map<String, Value> {
    let mut out = Map::new();
    match (answer, &question.kind) {
        (Answer::Binary { probability, .. }, _) => {
            out.insert("type".to_string(), Value::from("noul"));
            out.insert("noul".to_string(), Value::from(*probability));
        }
        (
            Answer::Choice {
                index,
                probabilities,
                ..
            },
            QuestionKind::Choice(options),
        ) => {
            out.insert("type".to_string(), Value::from("choice"));
            out.insert(
                "choice".to_string(),
                Value::from(options[*index].value.key()),
            );
            let probabilities = options
                .iter()
                .zip(probabilities)
                .map(|(option, probability)| (option.value.key(), Value::from(*probability)))
                .collect();
            out.insert("probabilities".to_string(), Value::Object(probabilities));
        }
        (
            Answer::Score {
                score,
                probabilities,
                ..
            },
            QuestionKind::Score(levels),
        ) => {
            out.insert("type".to_string(), Value::from("score"));
            out.insert("score".to_string(), Value::from(*score));
            let legend = levels
                .iter()
                .enumerate()
                .map(|(index, level)| (index.to_string(), Value::String(text(&level.label))))
                .collect();
            out.insert("legend".to_string(), Value::Object(legend));
            let probabilities = probabilities
                .iter()
                .enumerate()
                .map(|(index, probability)| (index.to_string(), Value::from(*probability)))
                .collect();
            out.insert("probabilities".to_string(), Value::Object(probabilities));
        }
        // Decoders pair Choice and Score answers only with matching question
        // kinds, so the mismatched pairs in this arm cannot occur.
        (Answer::Refusal, _) | (Answer::Choice { .. } | Answer::Score { .. }, _) => {
            out.insert("type".to_string(), Value::from("refusal"));
        }
    }
    out
}
