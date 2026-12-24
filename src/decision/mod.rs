//! Typed canonical model for decision requests (`decision-api.spec.md` §5)
//! and conversion between the wire formats of the providers.
//!
//! System One, OpenRouter and Gemini share the shape of questions and answers, see [`system_one`].

mod gemini;
mod openai;
mod openrouter;
mod system_one;

pub use gemini::blocked_prompt;

use crate::media::Attachment;
use crate::urp::TokenCounts;
use serde_json::{Map, Value};

/// Wire format of a decision endpoint or Channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecisionFormat {
    SystemOne,
    OpenaiDecisions,
    /// Shares its path with OpenAI and its questions with System One.
    OpenrouterDecisions,
    Gemini,
}

impl DecisionFormat {
    pub const ALL: [Self; 4] = [
        Self::SystemOne,
        Self::OpenaiDecisions,
        Self::OpenrouterDecisions,
        Self::Gemini,
    ];

    /// DR-P1: upstream path for a Channel whose effective API type is this format.
    pub fn upstream_path(self) -> &'static str {
        match self {
            Self::SystemOne => "/v1/systemone",
            Self::OpenaiDecisions | Self::OpenrouterDecisions => "/v1/decisions",
            Self::Gemini => "/v1beta/decisions",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::SystemOne => "system_one",
            Self::OpenaiDecisions => "openai_decisions",
            Self::OpenrouterDecisions => "openrouter_decisions",
            Self::Gemini => "gemini_decisions",
        }
    }

    pub fn decode_request(self, body: &Map<String, Value>) -> Result<DecisionRequest, String> {
        match self {
            Self::SystemOne => system_one::decode_request(body),
            Self::OpenaiDecisions => openai::decode_request(body),
            Self::OpenrouterDecisions => openrouter::decode_request(body),
            Self::Gemini => gemini::decode_request(body),
        }
    }

    /// Encodes `request` as an upstream body in this format. The caller sets `model`.
    pub fn encode_request(self, request: &DecisionRequest) -> Result<Map<String, Value>, String> {
        match self {
            Self::SystemOne => system_one::encode_request(request),
            Self::OpenaiDecisions => openai::encode_request(request),
            Self::OpenrouterDecisions => openrouter::encode_request(request),
            Self::Gemini => gemini::encode_request(request),
        }
    }

    /// Decodes an upstream response body in this format into one answer per question.
    pub fn decode_answers(
        self,
        request: &DecisionRequest,
        body: &Value,
    ) -> Result<Vec<Answer>, String> {
        let questions = &request.questions;
        let answers = match self {
            Self::OpenaiDecisions => openai::decode_answers(request, body),
            Self::SystemOne | Self::OpenrouterDecisions => {
                system_one::decode_answers(questions, question_keys(questions)?, body)
            }
            Self::Gemini => system_one::decode_answers(questions, gemini::keys(questions)?, body),
        }?;
        for (index, answer) in answers.iter().enumerate() {
            answer
                .check()
                .map_err(|message| format!("answers[{index}]: {message}"))?;
        }
        Ok(answers)
    }

    /// Encodes a downstream response body in this format.
    pub fn encode_response(
        self,
        request: &DecisionRequest,
        answers: &[Answer],
        usage: &TokenCounts,
        model: &str,
    ) -> Result<Value, String> {
        match self {
            Self::SystemOne => system_one::encode_response(self, request, answers, usage, model),
            Self::OpenaiDecisions => Ok(openai::encode_response(request, answers, usage, model)),
            Self::OpenrouterDecisions => {
                openrouter::encode_response(request, answers, usage, model)
            }
            Self::Gemini => gemini::encode_response(request, answers, usage),
        }
    }

    /// The `confidence` of an answer. System One and Gemini publish what the number means, and a
    /// client compares it with a fixed threshold, so the number of another provider does not fit.
    fn confidence(self, answer: &Answer) -> Option<f64> {
        match (self, answer) {
            (Self::SystemOne, Answer::Choice { probabilities, .. }) => {
                Some(choice_concentration(probabilities))
            }
            (Self::SystemOne, Answer::Score { probabilities, .. }) => {
                Some(score_concentration(probabilities))
            }
            (Self::SystemOne | Self::OpenaiDecisions, Answer::Binary { .. }) => None,
            (
                Self::Gemini,
                Answer::Binary {
                    probability,
                    confidence,
                },
            ) => Some(confidence.unwrap_or(probability.max(1.0 - probability))),
            (
                Self::Gemini,
                Answer::Choice {
                    index,
                    probabilities,
                    ..
                },
            ) => Some(probabilities[*index]),
            // The formula for scores is not public.
            (
                _,
                Answer::Binary { confidence, .. }
                | Answer::Choice { confidence, .. }
                | Answer::Score { confidence, .. },
            ) => *confidence,
            (_, Answer::Refusal) => None,
        }
    }
}

/// How far the top probability is above an even split, from 0 to 1.
fn choice_concentration(probabilities: &[f64]) -> f64 {
    let count = probabilities.len() as f64;
    let top = probabilities.iter().copied().fold(0.0, f64::max);
    match probabilities.len() {
        0 | 1 => 1.0,
        _ => ((count * top - 1.0) / (count - 1.0)).max(0.0),
    }
}

/// One minus the distance from the most likely level, relative to that of an even split.
fn score_concentration(probabilities: &[f64]) -> f64 {
    if probabilities.len() < 2 {
        return 1.0;
    }
    let mut mode = 0;
    for (level, probability) in probabilities.iter().enumerate() {
        if *probability > probabilities[mode] {
            mode = level;
        }
    }
    let levels = probabilities.iter().enumerate();
    let spread: f64 = levels
        .map(|(level, probability)| probability * level.abs_diff(mode) as f64)
        .sum();
    let count = probabilities.len() as f64;
    let middle = (count - 1.0) / 2.0;
    let even: f64 = (0..probabilities.len())
        .map(|level| (level as f64 - middle).abs())
        .sum();
    (1.0 - spread * count / even).max(0.0)
}

#[derive(Debug, Clone, PartialEq)]
pub struct DecisionRequest {
    /// The evidence, in the order of the client.
    pub input: Vec<InputPart>,
    pub questions: Vec<Question>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum InputPart {
    Text(String),
    /// Evidence that the client structured itself.
    Json(Value),
    Media(Attachment),
}

impl InputPart {
    fn is_media(&self) -> bool {
        matches!(self, Self::Media(_))
    }
}

/// The parts without media as one text.
fn joined_text(parts: &[InputPart]) -> String {
    let texts = parts.iter().filter_map(|part| match part {
        InputPart::Text(text) => Some(text.clone()),
        InputPart::Json(value) => Some(text(value)),
        InputPart::Media(_) => None,
    });
    texts.collect::<Vec<_>>().join("\n\n")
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
        confidence: Option<f64>,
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

impl Answer {
    /// Whether the probabilities can be true. The options of one question exclude each other.
    fn check(&self) -> Result<(), String> {
        /// A probability of one can come out slightly above it in floating point.
        const EXCESS: f64 = 1e-6;
        /// Providers round each option on its own, so their sum is less exact.
        const SUM_EXCESS: f64 = 0.05;
        let probabilities = match self {
            Self::Binary { probability, .. } => std::slice::from_ref(probability),
            Self::Choice { probabilities, .. } | Self::Score { probabilities, .. } => probabilities,
            Self::Refusal => return Ok(()),
        };
        let possible = -EXCESS..=1.0 + EXCESS;
        if let Some(wrong) = probabilities.iter().find(|value| !possible.contains(value)) {
            return Err(format!("probability {wrong} is not between 0 and 1"));
        }
        let sum: f64 = probabilities.iter().sum();
        if sum > 1.0 + SUM_EXCESS {
            return Err(format!("probabilities add up to {sum}"));
        }
        Ok(())
    }
}

/// How a format writes the parts of an answer.
struct AnswerSpelling {
    /// The type of a yes-or-no answer, and the member with its probability.
    binary: (&'static str, &'static str),
    /// Whether a value stands for the option.
    names: fn(&Value, &ChoiceValue) -> bool,
    /// The probability of an option or of a level, in the member `probabilities`.
    option: fn(&Value, &ChoiceValue) -> Option<f64>,
    level: fn(&Value, usize) -> Option<f64>,
}

impl AnswerSpelling {
    fn decode(
        &self,
        path: &str,
        question: &Question,
        answer: &Map<String, Value>,
    ) -> Result<Answer, String> {
        let kind = answer.get("type").and_then(Value::as_str);
        let confidence = answer.get("confidence").and_then(Value::as_f64);
        let listed = answer.get("probabilities").unwrap_or(&Value::Null);
        // A provider may leave out an unlikely option. OpenRouter leaves out all of them for some
        // models, and nobody can make those up.
        let filled = |found: Vec<Option<f64>>| match found.iter().all(Option::is_none) {
            true => Err(format!("{path} has no probabilities")),
            false => Ok(found.into_iter().map(Option::unwrap_or_default).collect()),
        };
        let (binary, member) = self.binary;
        match (&question.kind, kind) {
            (_, Some("refusal")) => Ok(Answer::Refusal),
            (QuestionKind::Binary { .. }, Some(kind)) if kind == binary => Ok(Answer::Binary {
                probability: number(answer, member, path)?,
                confidence,
            }),
            (QuestionKind::Choice(options), Some("choice")) => {
                let chosen = answer.get("choice").unwrap_or(&Value::Null);
                let index = options
                    .iter()
                    .position(|option| (self.names)(chosen, &option.value))
                    .ok_or_else(|| format!("{path}.choice {chosen} is not an option"))?;
                let found = options
                    .iter()
                    .map(|option| (self.option)(listed, &option.value));
                Ok(Answer::Choice {
                    index,
                    probabilities: filled(found.collect())?,
                    confidence,
                })
            }
            (QuestionKind::Score(levels), Some("score")) => {
                let found = (0..levels.len()).map(|level| (self.level)(listed, level));
                Ok(Answer::Score {
                    score: number(answer, "score", path)?,
                    probabilities: filled(found.collect())?,
                    confidence,
                })
            }
            _ => Err(format!(
                "{path} has type {} that does not match its question",
                kind.unwrap_or("<missing>")
            )),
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
fn question_keys(questions: &[Question]) -> Result<Vec<String>, String> {
    question_keys_where(questions, |_| true)
}

/// The names that `fits` accepts are the keys. Any other question gets one of the gateway.
fn question_keys_where(
    questions: &[Question],
    fits: impl Fn(&str) -> bool,
) -> Result<Vec<String>, String> {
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
            Some(name) if fits(name) => name.clone(),
            _ => {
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
