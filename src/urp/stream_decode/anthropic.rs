//! Upstream Anthropic Messages SSE stream to URP stream events.

mod blocks;
mod json_input;
mod state;
mod usage;

use super::{EventTx, SseFrameHandler, SseFramePuller, StreamDecodeRequest};
use crate::error::AppResult;
use crate::payload::sse::Frames;
use crate::urp::UrpStreamEvent;
use crate::urp::decode::split_extra;
use crate::urp::stream_metrics::StreamRuntimeMetrics;
pub(crate) use json_input::CustomToolInputDecoder;
use serde_json::Value;
use state::{AnthropicMessagesStreamState, Flow};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Mutex;

impl SseFrameHandler for AnthropicMessagesStreamState {
    fn pop_local(&mut self) -> Option<UrpStreamEvent> {
        self.pop_local()
    }

    async fn flush_visible_output_bytes(&mut self) {
        self.flush_visible_output_bytes().await;
    }

    async fn on_frame(&mut self, event: crate::payload::sse::Frame) -> AppResult<bool> {
        match self.on_sse_event(event).await {
            Flow::Continue => Ok(false),
            Flow::Terminal(name) => {
                self.finish(Some(name)).await;
                Ok(true)
            }
            Flow::Stop => {
                self.flush_visible_output_bytes().await;
                Ok(true)
            }
        }
    }

    async fn on_eof(&mut self) -> AppResult<()> {
        self.finish(None).await;
        Ok(())
    }
}

/// Pull-based Anthropic Messages stream decoder running directly on the caller's task.
pub(crate) struct AnthropicStreamPuller(SseFramePuller<AnthropicMessagesStreamState>);

impl AnthropicStreamPuller {
    pub(crate) fn new(
        urp: &StreamDecodeRequest,
        upstream_resp: reqwest::Response,
        started_at: Option<std::time::Instant>,
        runtime_metrics: Option<Arc<Mutex<StreamRuntimeMetrics>>>,
        idle_timeout_ms: u64,
    ) -> Self {
        Self(SseFramePuller::new(
            upstream_resp,
            idle_timeout_ms,
            AnthropicMessagesStreamState::new(urp, EventTx::local(), started_at, runtime_metrics),
        ))
    }

    pub(crate) async fn flush_metrics(&mut self) {
        self.0.flush_metrics().await;
    }

    pub(crate) async fn next(&mut self) -> AppResult<Option<UrpStreamEvent>> {
        self.0.next().await
    }
}

#[cfg(test)]
pub(crate) async fn stream_messages_to_urp_events(
    urp: &StreamDecodeRequest,
    upstream_resp: reqwest::Response,
    tx: tokio::sync::mpsc::Sender<crate::urp::UrpStreamEvent>,
    started_at: Option<std::time::Instant>,
    runtime_metrics: Option<Arc<Mutex<StreamRuntimeMetrics>>>,
    idle_timeout_ms: u64,
) -> AppResult<()> {
    stream_messages_to_urp_events_tx(
        urp,
        upstream_resp,
        EventTx::Plain(tx),
        started_at,
        runtime_metrics,
        idle_timeout_ms,
    )
    .await
}

pub(super) async fn stream_messages_to_urp_events_tx(
    urp: &StreamDecodeRequest,
    upstream_resp: reqwest::Response,
    tx: EventTx,
    started_at: Option<std::time::Instant>,
    runtime_metrics: Option<Arc<Mutex<StreamRuntimeMetrics>>>,
    idle_timeout_ms: u64,
) -> AppResult<()> {
    let mut state = AnthropicMessagesStreamState::new(urp, tx, started_at, runtime_metrics);
    let mut stream = Frames::new(upstream_resp, idle_timeout_ms, false);
    let mut terminal_event = None;
    loop {
        let event = match stream.next().await {
            Ok(Some(event)) => event,
            Ok(None) => break,
            Err(error) => {
                state.flush_visible_output_bytes().await;
                return Err(error.into_app());
            }
        };
        let flow = state.on_sse_event(event).await;
        match flow {
            Flow::Continue => {}
            Flow::Terminal(name) => {
                terminal_event = Some(name);
                break;
            }
            Flow::Stop => {
                state.flush_visible_output_bytes().await;
                return Ok(());
            }
        }
    }
    state.finish(terminal_event).await;
    Ok(())
}

/// The wire members of a JSON object except `ignored` and internal keys.
fn object_without_keys(value: &Value, ignored: &[&str]) -> HashMap<String, Value> {
    value
        .as_object()
        .map_or_else(HashMap::new, |object| split_extra(object, ignored))
}
