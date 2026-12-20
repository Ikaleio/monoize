pub mod anthropic;
pub mod gemini;
pub mod openai_chat;
pub mod openai_image;
pub mod openai_responses;
pub mod replicate;

use crate::config::ProviderType;
use crate::error::{AppError, AppResult};
use crate::urp::UrpStreamEvent;
use crate::urp::capabilities::ChatWirePaths;
use crate::urp::stream_metrics::{StreamRuntimeMetrics, mark_stream_ttft_if_needed};
use axum::http::StatusCode;
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use tokio::sync::{Mutex, mpsc};

/// Minimal protocol metadata needed by upstream stream decoders.
#[derive(Clone, Debug, Default)]
pub(crate) struct StreamDecodeRequest {
    pub(crate) model: String,
    pub(crate) audio_output_format: Option<String>,
    pub(crate) messages_custom_tool_names: HashSet<String>,
}

impl StreamDecodeRequest {
    pub(crate) fn new(
        model: impl Into<String>,
        audio_output_format: Option<String>,
        messages_custom_tool_names: HashSet<String>,
    ) -> Self {
        Self {
            model: model.into(),
            audio_output_format,
            messages_custom_tool_names,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_model(model: impl Into<String>) -> Self {
        Self {
            model: model.into(),
            audio_output_format: None,
            messages_custom_tool_names: HashSet::new(),
        }
    }
}

pub(crate) struct StreamDecodeContext {
    pub started_at: Option<std::time::Instant>,
    pub runtime_metrics: Option<Arc<Mutex<StreamRuntimeMetrics>>>,
    pub idle_timeout_ms: u64,
    pub chat_wire_paths: Option<ChatWirePaths>,
}

/// Zero-copy-when-unescaped `Cow<'a, str>` serde deserializer shared by the
/// streaming delta fast paths.
pub(super) struct CowStr<'a>(pub(super) std::borrow::Cow<'a, str>);

impl<'de: 'a, 'a> serde::de::Deserialize<'de> for CowStr<'a> {
    fn deserialize<D: serde::de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = CowStr<'de>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("string")
            }
            fn visit_borrowed_str<E: serde::de::Error>(
                self,
                v: &'de str,
            ) -> Result<Self::Value, E> {
                Ok(CowStr(std::borrow::Cow::Borrowed(v)))
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(CowStr(std::borrow::Cow::Owned(v.to_owned())))
            }
            fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(CowStr(std::borrow::Cow::Owned(v)))
            }
        }
        d.deserialize_str(V)
    }
}

/// Event sink supporting unboxed channels (tests, probes), boxed channels
/// (rare fallback pipelines), and in-task local queues (zero-task fused live
/// streaming pipelines without intermediate channels or per-event `Box` allocs).
pub(crate) enum EventTx {
    Plain(mpsc::Sender<UrpStreamEvent>),
    Boxed(mpsc::Sender<Box<UrpStreamEvent>>),
    Local(VecDeque<UrpStreamEvent>),
}

impl EventTx {
    pub(crate) fn local() -> Self {
        Self::Local(VecDeque::with_capacity(4))
    }

    #[inline]
    pub(crate) fn pop_local(&mut self) -> Option<UrpStreamEvent> {
        match self {
            Self::Local(buf) => buf.pop_front(),
            Self::Plain(_) | Self::Boxed(_) => None,
        }
    }

    pub(crate) async fn send(&mut self, event: UrpStreamEvent) -> Result<(), &'static str> {
        match self {
            Self::Plain(tx) => tx.send(event).await.map_err(|_| "channel closed"),
            Self::Boxed(tx) => tx.send(Box::new(event)).await.map_err(|_| "channel closed"),
            Self::Local(buf) => {
                buf.push_back(event);
                Ok(())
            }
        }
    }

    pub(crate) fn is_closed(&self) -> bool {
        match self {
            Self::Plain(tx) => tx.is_closed(),
            Self::Boxed(tx) => tx.is_closed(),
            Self::Local(_) => false,
        }
    }
}

pub(super) async fn flush_visible_bytes(
    pending: &mut u64,
    runtime_metrics: &Option<Arc<Mutex<StreamRuntimeMetrics>>>,
) {
    let bytes = std::mem::take(pending);
    if bytes == 0 {
        return;
    }
    if let Some(metrics) = runtime_metrics.as_ref() {
        let mut guard = metrics.lock().await;
        guard.visible_output_bytes = guard.visible_output_bytes.saturating_add(bytes);
    }
}

pub(super) trait SseFrameHandler {
    fn pop_local(&mut self) -> Option<UrpStreamEvent>;
    async fn flush_visible_output_bytes(&mut self);
    async fn on_frame(&mut self, frame: crate::payload::sse::Frame) -> AppResult<bool>;
    async fn on_eof(&mut self) -> AppResult<()>;
    fn accept_idle_as_eof(&self) -> bool {
        false
    }
}

pub(super) struct SseFramePuller<S> {
    frames: crate::payload::sse::Frames,
    state: S,
    done: bool,
}

impl<S: SseFrameHandler> SseFramePuller<S> {
    pub(super) fn new(upstream_resp: reqwest::Response, idle_timeout_ms: u64, state: S) -> Self {
        Self {
            frames: crate::payload::sse::Frames::new(upstream_resp, idle_timeout_ms, false),
            state,
            done: false,
        }
    }

    pub(super) async fn flush_metrics(&mut self) {
        self.state.flush_visible_output_bytes().await;
    }

    pub(super) async fn next(&mut self) -> AppResult<Option<UrpStreamEvent>> {
        loop {
            if let Some(event) = self.state.pop_local() {
                return Ok(Some(event));
            }
            if self.done {
                return Ok(None);
            }
            let event = match self.frames.next().await {
                Ok(Some(event)) => event,
                Ok(None) => {
                    self.done = true;
                    self.state.on_eof().await?;
                    continue;
                }
                Err(crate::payload::sse::SseError::Idle(_)) if self.state.accept_idle_as_eof() => {
                    self.done = true;
                    self.state.on_eof().await?;
                    continue;
                }
                Err(error) => {
                    self.done = true;
                    self.state.flush_visible_output_bytes().await;
                    return Err(error.into_app());
                }
            };
            match self.state.on_frame(event).await {
                Ok(false) => {}
                Ok(true) => self.done = true,
                Err(error) => {
                    self.done = true;
                    self.state.flush_visible_output_bytes().await;
                    return Err(error);
                }
            }
        }
    }
}

/// Pull-based upstream event stream that drives Chat, Responses (HTTP/WS/local),
/// Anthropic, and Gemini decoders directly on the caller's task without spawning
/// a second Tokio task or intermediate `mpsc` channel. Rare image/replicate
/// streams fall back to a spawned task.
pub(crate) struct UpstreamEventStream {
    decoder: Decoder,
    pending_ttft: Option<(std::time::Instant, Arc<Mutex<StreamRuntimeMetrics>>)>,
}

enum Decoder {
    Chat(Box<openai_chat::ChatStreamPuller>),
    Responses(Box<openai_responses::ResponsesStreamPuller>),
    Anthropic(Box<anthropic::AnthropicStreamPuller>),
    Gemini(Box<gemini::GeminiStreamPuller>),
    Spawned {
        rx: mpsc::Receiver<Box<UrpStreamEvent>>,
        handle: Option<tokio::task::JoinHandle<AppResult<()>>>,
    },
}

impl UpstreamEventStream {
    pub(crate) fn from_http(
        urp: StreamDecodeRequest,
        pending_request_envelope_extra: Option<HashMap<String, Value>>,
        provider_type: ProviderType,
        upstream_resp: reqwest::Response,
        context: StreamDecodeContext,
    ) -> Self {
        let pending_ttft = context.started_at.zip(context.runtime_metrics.clone());
        let decoder = match provider_type {
            ProviderType::ChatCompletion => Decoder::Chat(Box::new(
                openai_chat::ChatStreamPuller::new(&urp, upstream_resp, context),
            )),
            ProviderType::Responses => Decoder::Responses(Box::new(
                openai_responses::ResponsesStreamPuller::from_http(
                    &urp,
                    pending_request_envelope_extra,
                    upstream_resp,
                    context.started_at,
                    context.runtime_metrics,
                    context.idle_timeout_ms,
                ),
            )),
            ProviderType::Messages => {
                Decoder::Anthropic(Box::new(anthropic::AnthropicStreamPuller::new(
                    &urp,
                    upstream_resp,
                    context.started_at,
                    context.runtime_metrics,
                    context.idle_timeout_ms,
                )))
            }
            ProviderType::Gemini => Decoder::Gemini(Box::new(gemini::GeminiStreamPuller::new(
                &urp,
                upstream_resp,
                context.started_at,
                context.runtime_metrics,
                context.idle_timeout_ms,
            ))),
            _ => {
                let (decoded_tx, decoded_rx) = mpsc::channel::<Box<UrpStreamEvent>>(8);
                let handle = crate::payload::spawn(Box::pin(async move {
                    stream_upstream_to_urp_events_boxed(
                        &urp,
                        pending_request_envelope_extra,
                        provider_type,
                        upstream_resp,
                        decoded_tx,
                        context,
                    )
                    .await
                }));
                Decoder::Spawned {
                    rx: decoded_rx,
                    handle: Some(handle),
                }
            }
        };
        Self {
            decoder,
            pending_ttft,
        }
    }

    pub(crate) fn from_responses_ws_frames(
        urp: &StreamDecodeRequest,
        pending_request_envelope_extra: Option<HashMap<String, Value>>,
        frames: mpsc::Receiver<AppResult<(String, String)>>,
        started_at: Option<std::time::Instant>,
        runtime_metrics: Option<Arc<Mutex<StreamRuntimeMetrics>>>,
        idle_timeout_ms: u64,
    ) -> Self {
        let pending_ttft = started_at.zip(runtime_metrics.clone());
        let decoder = Decoder::Responses(Box::new(
            openai_responses::ResponsesStreamPuller::from_ws_frames(
                urp,
                pending_request_envelope_extra,
                frames,
                started_at,
                runtime_metrics,
                idle_timeout_ms,
            ),
        ));
        Self {
            decoder,
            pending_ttft,
        }
    }

    pub(crate) fn from_responses_local_frames(
        urp: &StreamDecodeRequest,
        pending_request_envelope_extra: Option<HashMap<String, Value>>,
        local_frames: Vec<String>,
        started_at: Option<std::time::Instant>,
        runtime_metrics: Option<Arc<Mutex<StreamRuntimeMetrics>>>,
        idle_timeout_ms: u64,
    ) -> Self {
        let pending_ttft = started_at.zip(runtime_metrics.clone());
        let decoder = Decoder::Responses(Box::new(
            openai_responses::ResponsesStreamPuller::from_local_frames(
                urp,
                pending_request_envelope_extra,
                local_frames,
                started_at,
                runtime_metrics,
                idle_timeout_ms,
            ),
        ));
        Self {
            decoder,
            pending_ttft,
        }
    }

    pub(crate) async fn next(&mut self) -> AppResult<Option<UrpStreamEvent>> {
        let event = match &mut self.decoder {
            Decoder::Chat(puller) => puller.next().await?,
            Decoder::Responses(puller) => puller.next().await?,
            Decoder::Anthropic(puller) => puller.next().await?,
            Decoder::Gemini(puller) => puller.next().await?,
            Decoder::Spawned { rx, handle } => match rx.recv().await {
                Some(event) => Some(*event),
                None => {
                    if let Some(handle) = handle.take() {
                        handle.await.map_err(decoder_join_error)??;
                    }
                    None
                }
            },
        };
        if let Some(event) = &event {
            mark_stream_ttft_if_needed(&mut self.pending_ttft, event).await;
        }
        Ok(event)
    }

    /// Flushes any pending decoder metrics and joins a spawned fallback task
    /// if the caller stopped pulling early (e.g. on transform/encode error).
    pub(crate) async fn shutdown(self) -> AppResult<()> {
        match self.decoder {
            Decoder::Chat(mut puller) => puller.flush_metrics().await,
            Decoder::Responses(mut puller) => puller.flush_metrics().await,
            Decoder::Anthropic(mut puller) => puller.flush_metrics().await,
            Decoder::Gemini(mut puller) => puller.flush_metrics().await,
            Decoder::Spawned { rx, handle } => {
                drop(rx);
                if let Some(handle) = handle {
                    handle.await.map_err(decoder_join_error)??;
                }
            }
        }
        Ok(())
    }

    /// Aborts any spawned fallback task immediately and drops the upstream source.
    pub(crate) fn abort(self) {
        if let Decoder::Spawned { rx, handle } = self.decoder {
            drop(rx);
            if let Some(handle) = handle {
                handle.abort();
            }
        }
    }
}

fn decoder_join_error(error: tokio::task::JoinError) -> AppError {
    AppError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "task_panic",
        error.to_string(),
    )
}

pub(crate) async fn stream_upstream_to_urp_events(
    urp: &StreamDecodeRequest,
    pending_request_envelope_extra: Option<HashMap<String, Value>>,
    provider_type: ProviderType,
    upstream_resp: reqwest::Response,
    tx: mpsc::Sender<UrpStreamEvent>,
    context: StreamDecodeContext,
) -> AppResult<()> {
    stream_upstream_to_urp_events_tx(
        urp,
        pending_request_envelope_extra,
        provider_type,
        upstream_resp,
        EventTx::Plain(tx),
        context,
    )
    .await
}

pub(crate) async fn stream_upstream_to_urp_events_boxed(
    urp: &StreamDecodeRequest,
    pending_request_envelope_extra: Option<HashMap<String, Value>>,
    provider_type: ProviderType,
    upstream_resp: reqwest::Response,
    tx: mpsc::Sender<Box<UrpStreamEvent>>,
    context: StreamDecodeContext,
) -> AppResult<()> {
    stream_upstream_to_urp_events_tx(
        urp,
        pending_request_envelope_extra,
        provider_type,
        upstream_resp,
        EventTx::Boxed(tx),
        context,
    )
    .await
}

async fn stream_upstream_to_urp_events_tx(
    urp: &StreamDecodeRequest,
    pending_request_envelope_extra: Option<HashMap<String, Value>>,
    provider_type: ProviderType,
    upstream_resp: reqwest::Response,
    tx: EventTx,
    context: StreamDecodeContext,
) -> AppResult<()> {
    let started_at = context.started_at;
    let idle_timeout_ms = context.idle_timeout_ms;
    match provider_type {
        ProviderType::Responses => {
            Box::pin(openai_responses::stream_responses_to_urp_events_tx(
                urp,
                pending_request_envelope_extra,
                upstream_resp,
                tx,
                started_at,
                context.runtime_metrics,
                idle_timeout_ms,
            ))
            .await
        }
        ProviderType::ChatCompletion => {
            Box::pin(openai_chat::stream_chat_to_urp_events_tx(
                urp,
                upstream_resp,
                tx,
                context,
            ))
            .await
        }
        ProviderType::Messages => {
            Box::pin(anthropic::stream_messages_to_urp_events_tx(
                urp,
                upstream_resp,
                tx,
                started_at,
                context.runtime_metrics,
                idle_timeout_ms,
            ))
            .await
        }
        ProviderType::Gemini => {
            Box::pin(gemini::stream_gemini_to_urp_events_tx(
                urp,
                upstream_resp,
                tx,
                started_at,
                context.runtime_metrics,
                idle_timeout_ms,
            ))
            .await
        }
        ProviderType::OpenaiImage | ProviderType::OpenrouterImage => {
            Box::pin(openai_image::stream_image_to_urp_events_tx(
                urp,
                upstream_resp,
                tx,
                started_at,
                context.runtime_metrics,
                idle_timeout_ms,
            ))
            .await
        }
        ProviderType::Replicate => {
            Box::pin(replicate::stream_replicate_to_urp_events_tx(
                urp,
                upstream_resp,
                tx,
                started_at,
                context.runtime_metrics,
                idle_timeout_ms,
            ))
            .await
        }
        ProviderType::SystemOne | ProviderType::OpenaiDecisions => Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "provider_type_not_supported",
            "decision channels serve only decision endpoints",
        )),
    }
}
