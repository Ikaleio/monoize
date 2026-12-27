//! Records what really went over the wire, for the API keys that ask for it.
//!
//! The request path hands pieces to a queue and never waits ([`record`]). One thread appends them to
//! a file per request, another one compresses finished files ([`writer`]) and moves out the long
//! texts that other captures have as well ([`shared`]). The database only knows whose capture it is
//! and how long it lives ([`store`]).

use crate::config::ProviderType;
use crate::decision::DecisionFormat;
use crate::handlers::DownstreamProtocol;
use crate::transforms::Plan;
use crate::urp::codec::images::{FormField, FormValue, decoded_len};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

mod headers;
mod queue;
mod record;
mod shared;
mod store;
mod view;
mod writer;

pub(crate) use queue::Reason;
pub(crate) use record::{
    AttemptRecorder, CallRecorder, CallSlot, Recorder, body_of, current_attempt, during, watching,
};
pub use store::{CaptureReady, CaptureRecord, RequestCaptureStore};
pub use view::ReadError;

const FORMAT_VERSION: u32 = 3;

/// The protocol that the client speaks, also of the endpoints that do not go through URP.
#[derive(Clone, Copy, Debug)]
pub(crate) enum CaptureDownstreamProtocol {
    Urp,
    Responses,
    ChatCompletions,
    AnthropicMessages,
    Gemini,
    ImageGenerations,
    ImageEdits,
    Embeddings,
    Decision(DecisionFormat),
}

impl From<DownstreamProtocol> for CaptureDownstreamProtocol {
    fn from(protocol: DownstreamProtocol) -> Self {
        match protocol {
            DownstreamProtocol::Urp => Self::Urp,
            DownstreamProtocol::Responses => Self::Responses,
            DownstreamProtocol::ChatCompletions => Self::ChatCompletions,
            DownstreamProtocol::AnthropicMessages => Self::AnthropicMessages,
            DownstreamProtocol::Gemini => Self::Gemini,
            // The endpoint for edits names itself, because only its path tells it apart.
            DownstreamProtocol::Images => Self::ImageGenerations,
        }
    }
}

impl CaptureDownstreamProtocol {
    fn as_str(self) -> &'static str {
        match self {
            Self::Urp => "urp",
            Self::Responses => "responses",
            Self::ChatCompletions => "chat_completions",
            Self::AnthropicMessages => "anthropic_messages",
            Self::Gemini => "gemini",
            Self::ImageGenerations => "image_generations",
            Self::ImageEdits => "image_edits",
            Self::Embeddings => "embeddings",
            Self::Decision(format) => format.as_str(),
        }
    }
}

/// The first line of a file. It has everything that the database needs, so that a file which a
/// crash left behind can still be registered.
#[derive(Serialize, Deserialize)]
struct Opening {
    /// Tells running captures apart. Means nothing after a restart.
    #[serde(skip)]
    capture: u64,
    #[serde(skip)]
    max_bytes: usize,
    id: String,
    request_id: String,
    user_id: String,
    api_key_id: String,
    created_at: String,
    created_at_ms: i64,
    /// How long an abnormal capture lives.
    retention_ms: i64,
    protocol: String,
    stream: bool,
}

impl Opening {
    fn first_line(&self) -> Value {
        let mut line = json!({"k": "start", "v": FORMAT_VERSION});
        let Ok(Value::Object(fields)) = serde_json::to_value(self) else {
            unreachable!("a struct with named fields is an object");
        };
        line.as_object_mut()
            .expect("written as an object above")
            .extend(fields);
        line
    }
}

/// A file that gets no more pieces.
struct Finished {
    opening: Opening,
    is_abnormal: bool,
}

pub(crate) struct AttemptInfo {
    /// Set by the recorder.
    pub(crate) number: u32,
    pub(crate) provider_id: String,
    pub(crate) channel_id: String,
    pub(crate) provider_type: ProviderType,
    pub(crate) upstream_model: String,
    pub(crate) transforms: Value,
}

impl AttemptInfo {
    fn line(&self, at_ms: u64) -> Value {
        json!({
            "k": "attempt",
            "t": at_ms,
            "n": self.number,
            "provider_id": self.provider_id,
            "channel_id": self.channel_id,
            "provider_type": self.provider_type.as_str(),
            "upstream_model": self.upstream_model,
            "transforms": self.transforms,
        })
    }
}

/// The rules that ran, but neither their settings nor their source.
pub(crate) fn transform_chain(plan: &Plan) -> Value {
    let rule =
        |(scope, transform, phase)| json!({"scope": scope, "transform": transform, "phase": phase});
    Value::Array(plan.rules().map(rule).collect())
}

/// A multipart form as JSON. It comes from the same fields as the body on the wire.
pub(crate) fn form_as_json(fields: &[FormField]) -> Value {
    let parts: Vec<Value> = fields
        .iter()
        .map(|FormField { name, value }| match value {
            FormValue::Text(text) => json!({"name": name, "text": text}),
            FormValue::File {
                filename,
                media_type,
                data,
            } => json!({
                "name": name,
                "filename": filename,
                "part_content_type": media_type,
                "byte_length": decoded_len(data).ok(),
                "data_base64": data,
            }),
        })
        .collect();
    json!({"content_type": "multipart/form-data", "parts": parts})
}
