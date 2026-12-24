//! Typed canonical model for embeddings, and conversion between the formats of OpenAI and Gemini.
//!
//! Only a request that changes its format comes through here. Any other keeps its body.

mod gemini;
mod openai;

pub use gemini::check_model;

use crate::media::Attachment;
use crate::payload;
use crate::urp::TokenCounts;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::Value;
use std::io::Read as _;

/// Wire format of an embedding endpoint or Channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmbeddingFormat {
    /// `POST /v1/embeddings`.
    Openai,
    /// The same with media and a task, which OpenRouter added.
    Openrouter,
    /// `embedContent` and `batchEmbedContents`.
    Gemini,
}

impl EmbeddingFormat {
    /// Whether the body of a client in this format suits the upstream as it is.
    pub fn is_native_to(self, upstream: Self) -> bool {
        (self == Self::Gemini) == (upstream == Self::Gemini)
    }

    pub fn decode_request(self, body: &Value) -> Result<EmbeddingRequest, String> {
        match self {
            Self::Openai | Self::Openrouter => openai::decode_request(body),
            Self::Gemini => gemini::decode_request(body),
        }
    }

    /// The bodies for an upstream, several when it takes fewer inputs at once.
    /// [`set_model`](Self::set_model) completes them.
    pub fn encode_request(self, request: &EmbeddingRequest) -> Result<Vec<Value>, String> {
        match self {
            Self::Openai => openai::encode_request(request, false).map(|body| vec![body]),
            Self::Openrouter => openai::encode_request(request, true).map(|body| vec![body]),
            Self::Gemini => gemini::encode_request(request),
        }
    }

    pub fn set_model(self, body: &mut Value, model: &str) {
        match self {
            Self::Openai | Self::Openrouter => {
                if let Some(members) = body.as_object_mut() {
                    members.insert("model".to_owned(), model.into());
                }
            }
            Self::Gemini => gemini::set_model(body, model),
        }
    }

    /// Puts the answers to the bodies of one request together.
    pub fn join_answers(answers: Vec<Value>) -> Value {
        match <[Value; 1]>::try_from(answers) {
            Ok([only]) => only,
            // Only Gemini gets more than one body.
            Err(answers) => gemini::join_answers(answers),
        }
    }

    /// Decodes an upstream response body into one vector per input.
    pub fn decode_answer(
        self,
        request: &EmbeddingRequest,
        body: Value,
    ) -> Result<Vec<Vector>, String> {
        let vectors = match self {
            Self::Openai | Self::Openrouter => openai::decode_answer(body),
            Self::Gemini => gemini::decode_answer(body),
        }?;
        request.check(&vectors)?;
        Ok(vectors)
    }

    /// Encodes a downstream response body.
    pub fn encode_answer(
        self,
        request: &EmbeddingRequest,
        vectors: Vec<Vector>,
        usage: Option<&TokenCounts>,
        model: &str,
    ) -> Result<Value, String> {
        match self {
            Self::Openai | Self::Openrouter => {
                openai::encode_answer(request, vectors, usage, model)
            }
            Self::Gemini => gemini::encode_answer(request, vectors, usage),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct EmbeddingRequest {
    /// The parts of one input share a vector.
    pub inputs: Vec<Vec<InputPart>>,
    /// Whether the client sent a list, also one with a single input.
    pub is_batch: bool,
    pub dimensions: Option<u64>,
    pub task: Option<Task>,
    pub wants_base64: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum InputPart {
    Text(String),
    Media(Attachment),
}

/// What the vector is for, as far as both formats have a name for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Task {
    Query,
    Document,
    Classification,
    Clustering,
}

type TaskNames = [(&'static str, Task); 4];

impl Task {
    fn read(names: &TaskNames, name: &str) -> Option<Self> {
        let known = names.iter().find(|(known, _)| *known == name)?;
        Some(known.1)
    }

    fn write(self, names: &TaskNames) -> &'static str {
        let known = names.iter().find(|(_, task)| *task == self);
        known.expect("every format names every task").0
    }
}

/// Keeps the numbers as the provider wrote them until the client needs another form.
#[derive(Debug, Clone, PartialEq)]
pub enum Vector {
    Numbers(Vec<Value>),
    /// A reference to the list in the spool, see [`payload::JsonKind::Vectors`].
    Stored {
        list: String,
        count: usize,
    },
    /// Little-endian `f32`, in standard Base64.
    Base64(String),
}

impl Vector {
    fn read(value: Value) -> Option<Self> {
        match value {
            Value::Array(numbers) => Some(Self::Numbers(numbers)),
            Value::String(text) => Some(match payload::list_len(&text) {
                Some(count) => Self::Stored { list: text, count },
                None => Self::Base64(text),
            }),
            _ => None,
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Numbers(numbers) => numbers.len(),
            Self::Stored { count, .. } => *count,
            Self::Base64(data) => {
                let padding = data.bytes().rev().take_while(|byte| *byte == b'=').count();
                (data.len() / 4 * 3).saturating_sub(padding) / size_of::<f32>()
            }
        }
    }

    fn into_numbers(self) -> Result<Value, String> {
        let data = match self {
            Self::Numbers(numbers) => return Ok(Value::Array(numbers)),
            Self::Stored { list, .. } => return Ok(Value::String(list)),
            Self::Base64(data) => data,
        };
        let bytes = STANDARD.decode(data).ok();
        let bytes = bytes.ok_or("an embedding is not valid Base64")?;
        let (numbers, []) = bytes.as_chunks() else {
            return Err("an embedding is not a list of 32-bit floats".to_owned());
        };
        let numbers = numbers.iter().map(|bytes| f32::from_le_bytes(*bytes));
        Ok(numbers
            .map(|number| Value::from(f64::from(number)))
            .collect())
    }

    fn into_base64(self) -> Result<Value, String> {
        let numbers: Option<Vec<f32>> = match self {
            Self::Base64(data) => return Ok(Value::String(data)),
            Self::Numbers(numbers) => numbers
                .iter()
                .map(|number| Some(number.as_f64()? as f32))
                .collect(),
            Self::Stored { list, .. } => {
                let mut text = Vec::with_capacity(payload::text_len(&list));
                payload::text_reader(&list)
                    .and_then(|mut reader| reader.read_to_end(&mut text))
                    .map_err(|error| format!("read payload spool: {error}"))?;
                serde_json::from_slice(&text).ok()
            }
        };
        let numbers = numbers.ok_or("an embedding holds no numbers")?;
        let bytes: Vec<u8> = numbers.into_iter().flat_map(f32::to_le_bytes).collect();
        Ok(Value::String(STANDARD.encode(bytes)))
    }
}

impl EmbeddingRequest {
    /// Whether the model would answer with a vector that ignores a part of the input. The older
    /// models of Gemini count only the text, and do not say so.
    pub fn exceeds(&self, model: &str) -> bool {
        const TEXT_MODELS: [&str; 3] = ["gemini-embedding-001", "embedding-001", "text-embedding-"];
        TEXT_MODELS.iter().any(|name| model.starts_with(name))
            && self.inputs.iter().any(|input| text_of(input).is_none())
    }

    /// A vector of another length or a missing one would spoil the index of the client in silence.
    fn check(&self, vectors: &[Vector]) -> Result<(), String> {
        let (wanted, count) = (self.inputs.len(), vectors.len());
        if wanted != count {
            return Err(format!("{count} embeddings for {wanted} inputs"));
        }
        let length = match self.dimensions {
            Some(dimensions) if dimensions > 0 => dimensions,
            _ => vectors.first().map_or(0, Vector::len) as u64,
        };
        let mut lengths = vectors.iter().map(|vector| vector.len() as u64);
        match lengths.find(|found| *found != length || *found == 0) {
            Some(found) => Err(format!(
                "an embedding of {found} instead of {length} numbers"
            )),
            None => Ok(()),
        }
    }
}

/// Takes a member out of a value that may be no object at all.
fn take(value: &mut Value, key: &str) -> Value {
    value.get_mut(key).map(Value::take).unwrap_or_default()
}

/// The text of an input. `None` when it holds media.
fn text_of(input: &[InputPart]) -> Option<String> {
    let texts = input.iter().map(|part| match part {
        InputPart::Text(text) => Some(text.as_str()),
        InputPart::Media(_) => None,
    });
    texts.collect()
}

fn dimensions(value: Option<&Value>) -> Result<Option<u64>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(value) => match value.as_u64() {
            Some(dimensions) => Ok(Some(dimensions)),
            None => Err("the dimensions must be a positive integer".to_owned()),
        },
    }
}
