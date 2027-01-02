//! Wire capture is optional. Only a recorded exchange creates a recorder or copies bodies.
use crate::config::ProviderType;
use crate::decision::DecisionFormat;
use crate::handlers::DownstreamProtocol;
use crate::payload::Spool;
use crate::transforms::Plan;
use crate::urp::Usage;
use crate::urp::codec::images::{FormField, FormValue, decoded_len};
use axum::{
    http::{HeaderMap, StatusCode},
    response::Response,
};
use bytes::Bytes;
use futures_util::{Stream, TryStreamExt as _};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum RequestCaptureMode {
    #[default]
    Off,
    On,
}

/// How long the captures of a key live. Normal ones live for at most an hour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum RequestCaptureRetention {
    #[serde(rename = "5m")]
    FiveMinutes,
    #[serde(rename = "1h")]
    OneHour,
    #[default]
    #[serde(rename = "24h")]
    OneDay,
    #[serde(rename = "7d")]
    SevenDays,
}

impl RequestCaptureRetention {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FiveMinutes => "5m",
            Self::OneHour => "1h",
            Self::OneDay => "24h",
            Self::SevenDays => "7d",
        }
    }

    pub fn duration_seconds(self) -> u64 {
        match self {
            Self::FiveMinutes => 300,
            Self::OneHour => 3_600,
            Self::OneDay => 86_400,
            Self::SevenDays => 604_800,
        }
    }
}

impl RequestCaptureMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            // The name from before there was only one way to be on. The previous version reads it
            // too, so its binary still starts after a rollback.
            Self::On => "capture-all",
        }
    }

    pub fn is_on(self) -> bool {
        self == Self::On
    }
}

/// RCD-C4 (`request-capture-dumps.spec.md`): 1 GiB default capture size budget.
pub const DEFAULT_REQUEST_CAPTURE_MAX_TOTAL_BYTES: u64 = 1_073_741_824;

/// The protocol that the client speaks, also of the endpoints that do not go through URP.
#[derive(Clone, Copy, Debug)]
pub enum CaptureDownstreamProtocol {
    Urp,
    Responses,
    ChatCompletions,
    AnthropicMessages,
    Gemini,
    ImageGenerations,
    ImageEdits,
    Embeddings,
    Rerank,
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
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Urp => "urp",
            Self::Responses => "responses",
            Self::ChatCompletions => "chat_completions",
            Self::AnthropicMessages => "anthropic_messages",
            Self::Gemini => "gemini",
            Self::ImageGenerations => "image_generations",
            Self::ImageEdits => "image_edits",
            Self::Embeddings => "embeddings",
            Self::Rerank => "rerank",
            Self::Decision(format) => format.as_str(),
        }
    }
}

pub struct AttemptInfo {
    /// Set by the recorder.
    pub number: u32,
    pub provider_id: String,
    pub channel_id: String,
    pub provider_type: ProviderType,
    pub upstream_model: String,
    pub transforms: Value,
}

/// Why a capture is worth keeping longer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Error,
    Retried,
    NoUsage,
    ClientLeft,
}

/// An attempt and its parallel sends share the lifetime of the downstream answer.
pub type Recorder = Arc<dyn Recording>;

#[async_trait::async_trait]
pub trait Capture: Send + Sync {
    async fn record(
        &self,
        auth: &crate::auth::AuthResult,
        request_id: Option<&str>,
        protocol: CaptureDownstreamProtocol,
        is_stream: bool,
    ) -> Option<Recorder>;
}

pub trait Recording: Send + Sync {
    fn answer(self: Arc<Self>, response: Response) -> Response;
    fn refused(&self, error: &crate::error::AppError);
    fn note_usage(&self, usage: Option<&Usage>);
    fn client_request(&self, sent: &HeaderMap, body: Value);
    fn attempt(self: Arc<Self>, info: AttemptInfo) -> AttemptRecorder;
    fn client_status(&self, status: StatusCode, sent: &HeaderMap);
    fn client_data(&self, bytes: &Bytes);
    fn client_file(&self, spool: &Arc<Spool>);
    fn note(&self, reason: Reason);
    fn call_text(&self, number: u32, via: &'static str, body: Bytes) -> u32;
    fn call_json(&self, number: u32, via: &'static str, body: Value) -> u32;
    fn end(&self, number: u32, error: Option<Value>);
    fn head(&self, call: u32, path: &str, sent: &HeaderMap);
    fn status(&self, call: u32, status: StatusCode, received: &HeaderMap);
    fn data(&self, call: u32, bytes: &Bytes);
    fn message_text(&self, call: u32, text: &str);
    fn message_json(&self, call: u32, value: &Value);
}

#[derive(Clone)]
pub struct AttemptRecorder {
    pub recorder: Recorder,
    pub number: u32,
}

impl AttemptRecorder {
    pub(crate) fn call_text(&self, via: &'static str, body: Bytes) -> CallRecorder {
        let call = self.recorder.call_text(self.number, via, body);
        CallRecorder {
            recorder: self.recorder.clone(),
            call,
        }
    }

    pub(crate) fn call_json(&self, via: &'static str, body: Value) -> CallRecorder {
        let call = self.recorder.call_json(self.number, via, body);
        CallRecorder {
            recorder: self.recorder.clone(),
            call,
        }
    }

    pub(crate) fn end(&self, error: Option<Value>) {
        self.recorder.end(self.number, error);
    }
}

/// One send to an upstream and everything that comes back for it.
#[derive(Clone)]
pub(crate) struct CallRecorder {
    recorder: Recorder,
    call: u32,
}

impl CallRecorder {
    pub(crate) fn head(&self, path: &str, sent: &HeaderMap) {
        self.recorder.head(self.call, path, sent);
    }

    pub(crate) fn status(&self, status: StatusCode, received: &HeaderMap) {
        self.recorder.status(self.call, status, received);
    }

    pub(crate) fn data(&self, bytes: &Bytes) {
        self.recorder.data(self.call, bytes);
    }

    pub(crate) fn message_text(&self, text: &str) {
        self.recorder.message_text(self.call, text);
    }

    pub(crate) fn message_json(&self, value: &Value) {
        self.recorder.message_json(self.call, value);
    }
}

/// The latest send of an attempt on a socket. The messages that follow belong to it.
#[derive(Clone, Default)]
pub(crate) struct CallSlot(Arc<Mutex<Option<CallRecorder>>>);

impl CallSlot {
    pub(crate) fn set(&self, call: Option<CallRecorder>) {
        *self.0.lock().unwrap() = call;
    }

    pub(crate) fn get(&self) -> Option<CallRecorder> {
        self.0.lock().unwrap().clone()
    }
}

tokio::task_local! {
    static ATTEMPT: AttemptRecorder;
    /// Where a handler leaves its recorder for whoever sends the answer.
    static STARTED: Arc<OnceLock<Recorder>>;
}

/// Runs a handler and returns the recorder of the capture that it started.
pub(crate) async fn watching<T>(
    enabled: bool,
    work: impl Future<Output = T>,
) -> (T, Option<Recorder>) {
    if !enabled {
        return (work.await, None);
    }
    let started = Arc::<OnceLock<Recorder>>::default();
    let output = STARTED.scope(started.clone(), work).await;
    (output, started.get().cloned())
}

/// Keep the recording alive until the outer response has taken ownership of it.
pub fn started(recorder: &Recorder) {
    let _ = STARTED.try_with(|started| started.set(recorder.clone()));
}

/// Lets the HTTP client below `work` record what it sends for this attempt.
pub(crate) async fn during<T>(
    attempt: Option<AttemptRecorder>,
    work: impl Future<Output = T>,
) -> T {
    match attempt {
        Some(attempt) => ATTEMPT.scope(attempt, work).await,
        None => work.await,
    }
}

pub(crate) fn current_attempt() -> Option<AttemptRecorder> {
    ATTEMPT.try_with(Clone::clone).ok()
}

/// The body of an upstream. When its request is recorded, so is every chunk, as it came and before
/// anything reads it.
pub(crate) fn body_of(
    mut response: reqwest::Response,
) -> impl Stream<Item = reqwest::Result<Bytes>> + Send {
    let call = response.extensions_mut().remove::<CallRecorder>();
    response.bytes_stream().inspect_ok(move |bytes| {
        if let Some(call) = &call {
            call.data(bytes);
        }
    })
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
