pub mod anthropic;
pub mod gemini;
pub mod openai_chat;
pub mod openai_responses;

use crate::error::AppResult;
use crate::payload::sse::WireEvent as Event;
use crate::urp::tool_signature::SignatureProjection;
use crate::urp::wire_options::{
    DownstreamStreamWireShaper, ResolvedDownstreamWire, shape_response_for_downstream_wire,
};
use crate::urp::{ProviderProtocol, UrpResponse, UrpStreamEvent, stream_events};
use serde_json::Value;
use tokio::sync::mpsc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DownstreamProtocol {
    Responses,
    ChatCompletions,
    AnthropicMessages,
    Gemini,
}

impl DownstreamProtocol {
    pub(crate) fn protocol(self) -> ProviderProtocol {
        match self {
            Self::Responses => ProviderProtocol::Responses,
            Self::ChatCompletions => ProviderProtocol::ChatCompletion,
            Self::AnthropicMessages => ProviderProtocol::Messages,
            Self::Gemini => ProviderProtocol::Gemini,
        }
    }

    pub(crate) fn is_same_family(self, upstream: crate::config::ProviderType) -> bool {
        matches!(
            (self, upstream),
            (Self::Responses, crate::config::ProviderType::Responses)
                | (
                    Self::ChatCompletions,
                    crate::config::ProviderType::ChatCompletion
                )
                | (
                    Self::AnthropicMessages,
                    crate::config::ProviderType::Messages
                )
                | (Self::Gemini, crate::config::ProviderType::Gemini)
        )
    }
}

pub(super) fn now_ts() -> i64 {
    jiff::Timestamp::now().as_second()
}

/// Downstream encoding options of one live stream or one replay.
#[derive(Debug, Clone)]
pub(crate) struct StreamEncodeOptions {
    pub logical_model: String,
    pub wire: ResolvedDownstreamWire,
    pub mask_sensitive_info: bool,
    /// The downstream Chat request's `stream_options.include_usage` (DC7).
    pub chat_include_usage: bool,
    /// STR3t: request controls a synthesized Responses object echoes.
    pub responses_request_echo: Option<Value>,
    /// True when streaming from a Codex Responses dialect upstream.
    pub responses_codex: bool,
}

#[cfg(test)]
impl StreamEncodeOptions {
    pub(crate) fn for_test(logical_model: &str) -> Self {
        Self {
            logical_model: logical_model.into(),
            wire: ResolvedDownstreamWire::default(),
            mask_sensitive_info: false,
            chat_include_usage: false,
            responses_request_echo: None,
            responses_codex: false,
        }
    }
}

/// One downstream protocol stream encoder (RSTRUCT-2, RSTRUCT-3). It owns its SSE sender and
/// all cross-event state. `run` and `replay` are its only drivers.
pub(crate) trait StreamEncoder: Send {
    /// The CTRL-8a signature projection applied to every event before the encoder sees it.
    /// `None` for a protocol that carries call signatures natively.
    fn signature_projection() -> Option<SignatureProjection>
    where
        Self: Sized;

    /// Replay only, before the first event. A response the downstream protocol cannot encode
    /// returns `Err` after the encoder emitted its native error, marked with
    /// `with_downstream_stream_terminal_sent` when that frame was delivered (FP6j).
    fn begin_replay(
        &mut self,
        response: &UrpResponse,
    ) -> impl Future<Output = AppResult<()>> + Send {
        let _ = response;
        async { Ok(()) }
    }

    fn on_event(&mut self, event: UrpStreamEvent) -> impl Future<Output = AppResult<()>> + Send;

    /// Called once after the last event, also when the input ended without `ResponseDone`.
    fn finish(&mut self) -> impl Future<Output = AppResult<()>> + Send;
}

struct Driver<E> {
    encoder: E,
    projection: Option<SignatureProjection>,
    /// Number of sequential `0..identity_nodes` ordinary nodes registered in
    /// `projection` with identity index mapping and zero pending controls/transports.
    identity_nodes: u32,
    projection_passthrough_disabled: bool,
}

impl<E: StreamEncoder> Driver<E> {
    fn new(encoder: E) -> Self {
        Self {
            encoder,
            projection: E::signature_projection(),
            identity_nodes: 0,
            projection_passthrough_disabled: false,
        }
    }

    async fn feed(&mut self, event: UrpStreamEvent) -> AppResult<()> {
        let Some(projection) = self.projection.as_mut() else {
            return self.encoder.on_event(event).await;
        };
        if !self.projection_passthrough_disabled {
            match &event {
                UrpStreamEvent::NodeDelta { node_index, .. }
                    if *node_index < self.identity_nodes =>
                {
                    return self.encoder.on_event(event).await;
                }
                UrpStreamEvent::NodeStart {
                    node_index, header, ..
                } => {
                    let triggers_projection = matches!(
                        header,
                        crate::urp::NodeHeader::NextDownstreamEnvelopeExtra
                            | crate::urp::NodeHeader::ToolCall {
                                signature: Some(_),
                                ..
                            }
                            | crate::urp::NodeHeader::Image {
                                id: Some(_),
                                metadata: crate::urp::MediaMetadata {
                                    signature: Some(_),
                                    ..
                                },
                                ..
                            }
                    );
                    if triggers_projection || *node_index != self.identity_nodes {
                        self.projection_passthrough_disabled = true;
                    } else {
                        self.identity_nodes += 1;
                    }
                }
                UrpStreamEvent::NodeDone {
                    node_index, node, ..
                } => {
                    let triggers_projection = matches!(
                        node,
                        crate::urp::Node::NextDownstreamEnvelopeExtra { .. }
                            | crate::urp::Node::ToolCall {
                                signature: Some(_),
                                ..
                            }
                            | crate::urp::Node::Image {
                                id: Some(_),
                                metadata: crate::urp::MediaMetadata {
                                    signature: Some(_),
                                    ..
                                },
                                ..
                            }
                    );
                    if triggers_projection || *node_index >= self.identity_nodes {
                        self.projection_passthrough_disabled = true;
                    }
                }
                UrpStreamEvent::NodeDelta { .. } => {
                    self.projection_passthrough_disabled = true;
                }
                _ => {}
            }
        }
        projection.push(event);
        while let Some(event) = projection.next_ready() {
            self.encoder.on_event(event).await?;
        }
        Ok(())
    }

    async fn end(mut self) -> AppResult<()> {
        if let Some(projection) = self.projection.as_mut() {
            projection.finish();
            while let Some(event) = projection.next_ready() {
                self.encoder.on_event(event).await?;
            }
        }
        self.encoder.finish().await
    }
}

/// Encodes the STR-14 replay of a complete response (RECON-8).
pub(crate) async fn replay<E: StreamEncoder>(
    mut encoder: E,
    response: UrpResponse,
) -> AppResult<()> {
    encoder.begin_replay(&response).await?;
    let mut driver = Driver::new(encoder);
    for event in stream_events::events_from_response(response) {
        driver.feed(event).await?;
    }
    driver.end().await
}

enum StreamEncoderInner {
    Responses(Box<Driver<openai_responses::ResponsesStreamEncoder>>),
    ChatCompletions(Box<Driver<openai_chat::ChatStreamEncoder>>),
    AnthropicMessages(Box<Driver<anthropic::MessagesStreamEncoder>>),
    Gemini(Box<Driver<gemini::GeminiStreamEncoder>>),
}

/// Direct in-task driver over any downstream `StreamEncoder`, allowing live
/// streaming pipelines to encode events without spawning a dedicated encoder
/// task or intermediate `mpsc` channel.
pub(crate) struct StreamEncoderDriver {
    inner: StreamEncoderInner,
    shaper: DownstreamStreamWireShaper,
}

impl StreamEncoderDriver {
    pub(crate) fn new(
        downstream: DownstreamProtocol,
        tx: mpsc::Sender<Event>,
        options: StreamEncodeOptions,
    ) -> Self {
        let shaper = DownstreamStreamWireShaper::new(downstream, &options.wire);
        let inner = match downstream {
            DownstreamProtocol::Responses => StreamEncoderInner::Responses(Box::new(Driver::new(
                openai_responses::ResponsesStreamEncoder::new(tx, options),
            ))),
            DownstreamProtocol::ChatCompletions => StreamEncoderInner::ChatCompletions(Box::new(
                Driver::new(openai_chat::ChatStreamEncoder::new(tx, options)),
            )),
            DownstreamProtocol::AnthropicMessages => {
                StreamEncoderInner::AnthropicMessages(Box::new(Driver::new(
                    anthropic::MessagesStreamEncoder::new(tx, options),
                )))
            }
            DownstreamProtocol::Gemini => StreamEncoderInner::Gemini(Box::new(Driver::new(
                gemini::GeminiStreamEncoder::new(tx, options),
            ))),
        };
        Self { inner, shaper }
    }

    pub(crate) async fn feed(&mut self, event: UrpStreamEvent) -> AppResult<()> {
        if !self.shaper.has_work() {
            return self.feed_shaped(event).await;
        }
        for event in self.shaper.shape_event(event) {
            self.feed_shaped(event).await?;
        }
        Ok(())
    }

    async fn feed_shaped(&mut self, event: UrpStreamEvent) -> AppResult<()> {
        match &mut self.inner {
            StreamEncoderInner::Responses(driver) => driver.feed(event).await,
            StreamEncoderInner::ChatCompletions(driver) => driver.feed(event).await,
            StreamEncoderInner::AnthropicMessages(driver) => driver.feed(event).await,
            StreamEncoderInner::Gemini(driver) => driver.feed(event).await,
        }
    }

    pub(crate) async fn end(self) -> AppResult<()> {
        match self.inner {
            StreamEncoderInner::Responses(driver) => driver.end().await,
            StreamEncoderInner::ChatCompletions(driver) => driver.end().await,
            StreamEncoderInner::AnthropicMessages(driver) => driver.end().await,
            StreamEncoderInner::Gemini(driver) => driver.end().await,
        }
    }
}

#[cfg(test)]
pub(crate) async fn encode_urp_stream(
    downstream: DownstreamProtocol,
    mut rx: mpsc::Receiver<UrpStreamEvent>,
    tx: mpsc::Sender<Event>,
    options: StreamEncodeOptions,
) -> AppResult<()> {
    let mut driver = StreamEncoderDriver::new(downstream, tx, options);
    while let Some(event) = rx.recv().await {
        driver.feed(event).await?;
    }
    driver.end().await
}

/// The synthetic downstream stream of a non-stream upstream response (RECON-8).
pub(crate) async fn replay_urp_response(
    downstream: DownstreamProtocol,
    mut response: UrpResponse,
    tx: mpsc::Sender<Event>,
    options: StreamEncodeOptions,
) -> AppResult<()> {
    // Shape before replay validation and before synthesizing node lifecycles.
    shape_response_for_downstream_wire(&mut response, downstream, &options.wire);
    match downstream {
        DownstreamProtocol::Responses => {
            replay(
                openai_responses::ResponsesStreamEncoder::new(tx, options),
                response,
            )
            .await
        }
        DownstreamProtocol::ChatCompletions => {
            replay(openai_chat::ChatStreamEncoder::new(tx, options), response).await
        }
        DownstreamProtocol::AnthropicMessages => {
            replay(anthropic::MessagesStreamEncoder::new(tx, options), response).await
        }
        DownstreamProtocol::Gemini => {
            replay(gemini::GeminiStreamEncoder::new(tx, options), response).await
        }
    }
}
