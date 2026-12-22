//! Typed canonical model for decision requests (`decision-api.spec.md` §5)
//! and conversion between the System One and OpenAI Decisions wire formats.

mod gemini;
mod openai;
mod system_one;

use serde_json::{Map, Value};

/// Wire format of a decision endpoint or Channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecisionFormat {
    SystemOne,
    OpenaiDecisions,
    GeminiDecisions,
}

impl DecisionFormat {
    pub const ALL: [Self; 3] = [
        Self::SystemOne,
        Self::OpenaiDecisions,
        Self::GeminiDecisions,
    ];

    /// DR-P1: upstream path for a Channel whose effective API type is this format.
    pub fn upstream_path(self) -> &'static str {
        match self {
            Self::SystemOne => "/v1/systemone",
            Self::OpenaiDecisions => "/v1/decisions",
            Self::GeminiDecisions => "/v1beta/decisions",
        }
    }

    /// DR-V3, DR-V4: shape checks that run before routing.
    pub fn validate_shape(self, body: &Map<String, Value>) -> Result<(), String> {
        match self {
            Self::SystemOne => system_one::validate_shape(body),
            Self::OpenaiDecisions => openai::validate_shape(body),
            Self::GeminiDecisions => gemini::validate_shape(body),
        }
    }

    pub fn decode_request(self, body: &Map<String, Value>) -> Result<DecisionRequest, String> {
        match self {
            Self::SystemOne => system_one::decode_request(body),
            Self::OpenaiDecisions => openai::decode_request(body),
            Self::GeminiDecisions => gemini::decode_request(body),
        }
    }

    /// Encodes `request` as an upstream body in this format. The caller sets `model`.
    pub fn encode_request(self, request: &DecisionRequest) -> Result<Map<String, Value>, String> {
        match self {
            Self::SystemOne => system_one::encode_request(request),
            Self::OpenaiDecisions => openai::encode_request(request),
            Self::GeminiDecisions => gemini::encode_request(request),
        }
    }

    /// Decodes an upstream response body in this format into one answer per question.
    pub fn decode_answers(
        self,
        request: &DecisionRequest,
        body: &Value,
    ) -> Result<Vec<Answer>, String> {
        match self {
            Self::SystemOne => system_one::decode_answers(request, body),
            Self::OpenaiDecisions => openai::decode_answers(request, body),
            Self::GeminiDecisions => gemini::decode_answers(request, body),
        }
    }

    /// Encodes a downstream response body in this format.
    pub fn encode_response(
        self,
        request: &DecisionRequest,
        answers: &[Answer],
        usage: &DecisionUsage,
        model: &str,
    ) -> Result<Value, String> {
        match self {
            Self::SystemOne => system_one::encode_response(request, answers, usage, model),
            Self::OpenaiDecisions => Ok(openai::encode_response(request, answers, usage, model)),
            Self::GeminiDecisions => gemini::encode_response(request, answers, usage, model),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DecisionRequest {
    pub input: DecisionInput,
    pub questions: Vec<Question>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DecisionInput {
    Text(String),
    /// A System One `state` that is a JSON object or array.
    Structured(Value),
    /// User content parts in input order.
    Parts(Vec<InputPart>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum InputPart {
    Text(String),
    Image {
        image_url: String,
        detail: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Question {
    pub name: Option<String>,
    pub instructions: Value,
    pub kind: QuestionKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum QuestionKind {
    Binary {
        when_true: Option<Value>,
        when_false: Option<Value>,
    },
    Choice(Vec<ChoiceOption>),
    Score(Vec<ScoreLevel>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChoiceOption {
    pub value: ChoiceValue,
    pub description: Option<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ChoiceValue {
    Text(String),
    Bool(bool),
}

impl ChoiceValue {
    fn from_json(value: &Value) -> Option<Self> {
        match value {
            Value::String(text) => Some(Self::Text(text.clone())),
            Value::Bool(flag) => Some(Self::Bool(*flag)),
            _ => None,
        }
    }

    fn to_json(&self) -> Value {
        match self {
            Self::Text(text) => Value::String(text.clone()),
            Self::Bool(flag) => Value::Bool(*flag),
        }
    }

    /// DR-B13: System One option key.
    fn key(&self) -> String {
        match self {
            Self::Text(text) => text.clone(),
            Self::Bool(flag) => flag.to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScoreLevel {
    pub label: Value,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    Binary {
        probability: f64,
    },
    /// `index` and `probabilities` follow the question's option order.
    Choice {
        index: usize,
        probabilities: Vec<f64>,
        confidence: Option<f64>,
    },
    /// `probabilities` follow the question's level order.
    Score {
        score: f64,
        probabilities: Vec<f64>,
        confidence: Option<f64>,
    },
    Refusal,
}

/// Token counts reported by a decision upstream (DR-S1).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DecisionUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cached_tokens: u64,
    pub cache_write_tokens: u64,
    pub cache_write_tokens_details: Option<crate::urp::CacheWriteTokensDetails>,
}

impl DecisionUsage {
    /// Reads `usage` from an upstream body. Absent counts read as zero.
    pub fn from_body(body: &Value) -> Self {
        let usage = body.get("usage");
        let count = |value: Option<&Value>| value.and_then(Value::as_u64).unwrap_or(0);
        let details = usage.and_then(|usage| usage.get("input_tokens_details"));
        let split = crate::urp::CacheWriteTokensDetails::from_wire(
            details.and_then(|d| d.get("cache_write_tokens_details")),
        );
        Self {
            input_tokens: count(usage.and_then(|u| {
                u.get("input_tokens")
                    .or_else(|| u.get("total_input_tokens"))
            })),
            output_tokens: count(usage.and_then(|u| {
                u.get("output_tokens")
                    .or_else(|| u.get("total_output_tokens"))
            })),
            cached_tokens: count(
                details
                    .and_then(|details| details.get("cached_tokens"))
                    .or_else(|| usage.and_then(|u| u.get("total_cached_tokens"))),
            ),
            cache_write_tokens: count(
                details.and_then(|details| details.get("cache_write_tokens")),
            )
            .max(split.as_ref().map_or(0, |s| s.total())),
            cache_write_tokens_details: split,
        }
    }
}

/// DR-B3: a string as itself, any other value as compact JSON.
fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// DR-B11: System One question keys for `questions`, in question order.
fn system_one_keys(questions: &[Question]) -> Result<Vec<String>, String> {
    let mut used = std::collections::HashSet::new();
    for name in questions
        .iter()
        .filter_map(|question| question.name.as_deref())
    {
        if !used.insert(name.to_string()) {
            return Err(format!("duplicate question name: {name}"));
        }
    }
    Ok(questions
        .iter()
        .enumerate()
        .map(|(index, question)| match &question.name {
            Some(name) => name.clone(),
            None => {
                let mut key = format!("q{index}");
                while !used.insert(key.clone()) {
                    key.push('_');
                }
                key
            }
        })
        .collect())
}

fn number(answer: &Map<String, Value>, field: &str, path: &str) -> Result<f64, String> {
    answer
        .get(field)
        .and_then(Value::as_f64)
        .ok_or_else(|| format!("{path}.{field} must be a number"))
}

fn insert_confidence(out: &mut Map<String, Value>, confidence: Option<f64>) {
    if let Some(confidence) = confidence {
        out.insert("confidence".to_string(), Value::from(confidence));
    }
}

fn kind_mismatch(path: &str, answer_type: Option<&str>) -> String {
    format!(
        "{path} has type {} that does not match its question",
        answer_type.unwrap_or("<missing>")
    )
}

pub(super) fn decode_keyed_answers(
    request: &DecisionRequest,
    body: &Value,
) -> Result<Vec<Answer>, String> {
    let answers = body
        .get("answers")
        .and_then(Value::as_object)
        .ok_or("answers must be an object")?;
    let keys = system_one_keys(&request.questions)?;
    keys.iter()
        .zip(&request.questions)
        .map(|(key, question)| {
            let path = format!("answers.{key}");
            let answer = answers
                .get(key)
                .and_then(Value::as_object)
                .ok_or_else(|| format!("{path} is missing"))?;
            decode_keyed_answer(&path, question, answer)
        })
        .collect()
}

fn decode_keyed_answer(
    path: &str,
    question: &Question,
    answer: &Map<String, Value>,
) -> Result<Answer, String> {
    let answer_type = answer.get("type").and_then(Value::as_str);
    if answer_type == Some("refusal") {
        return Ok(Answer::Refusal);
    }
    let confidence = answer.get("confidence").and_then(Value::as_f64);
    let probabilities = answer.get("probabilities").and_then(Value::as_object);
    let probability_of = |key: &str| {
        probabilities
            .and_then(|map| map.get(key))
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
    };
    match (&question.kind, answer_type) {
        (QuestionKind::Binary { .. }, Some("noul")) => Ok(Answer::Binary {
            probability: number(answer, "noul", path)?,
        }),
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

pub(super) fn encode_keyed_answers(
    request: &DecisionRequest,
    answers: &[Answer],
    include_noul_confidence: bool,
) -> Result<Map<String, Value>, String> {
    let keys = system_one_keys(&request.questions)?;
    let mut encoded = Map::new();
    for ((key, question), answer) in keys.into_iter().zip(&request.questions).zip(answers) {
        encoded.insert(
            key,
            encode_keyed_answer(question, answer, include_noul_confidence),
        );
    }
    Ok(encoded)
}

fn encode_keyed_answer(
    question: &Question,
    answer: &Answer,
    include_noul_confidence: bool,
) -> Value {
    let mut out = Map::new();
    match (answer, &question.kind) {
        (Answer::Binary { probability }, _) => {
            out.insert("type".to_string(), Value::from("noul"));
            out.insert("noul".to_string(), Value::from(*probability));
            if include_noul_confidence {
                out.insert(
                    "confidence".to_string(),
                    Value::from((*probability).max(1.0 - *probability)),
                );
            }
        }
        (
            Answer::Choice {
                index,
                probabilities,
                confidence,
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
            insert_confidence(&mut out, *confidence);
        }
        (
            Answer::Score {
                score,
                probabilities,
                confidence,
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
            insert_confidence(&mut out, *confidence);
        }
        // Decoders pair Choice and Score answers only with matching question
        // kinds, so the mismatched pairs in this arm cannot occur.
        (Answer::Refusal, _) | (Answer::Choice { .. } | Answer::Score { .. }, _) => {
            out.insert("type".to_string(), Value::from("refusal"));
        }
    }
    Value::Object(out)
}
