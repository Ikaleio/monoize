//! Upstream Gemini `streamGenerateContent` SSE or JSON array to URP stream events
//! (gemini-codec.spec.md GEM-8, GEM-10).

mod candidate;
mod convert;
mod fast_path;
mod framing;
mod grounding;
mod partial_args;
mod state;

use super::{EventTx, SseFrameHandler, SseFramePuller, StreamDecodeRequest};
use crate::error::AppResult;
use crate::payload::sse::{Frames, SseError};
use crate::urp::UrpStreamEvent;
use crate::urp::stream_metrics::StreamRuntimeMetrics;
use state::{Flow, GeminiStreamState};
use std::sync::Arc;
use tokio::sync::Mutex;

impl SseFrameHandler for GeminiStreamState {
    fn pop_local(&mut self) -> Option<UrpStreamEvent> {
        self.pop_local()
    }

    async fn flush_visible_output_bytes(&mut self) {
        self.flush_visible_output_bytes().await;
    }

    async fn on_frame(&mut self, event: crate::payload::sse::Frame) -> AppResult<bool> {
        match self.on_sse_data(event.data).await? {
            Flow::Continue => Ok(false),
            Flow::Done => {
                self.finish().await?;
                Ok(true)
            }
        }
    }

    async fn on_eof(&mut self) -> AppResult<()> {
        self.finish().await
    }

    fn accept_idle_as_eof(&self) -> bool {
        self.completed()
    }
}

/// Pull-based Gemini stream decoder running directly on the caller's task.
pub(crate) struct GeminiStreamPuller(SseFramePuller<GeminiStreamState>);

impl GeminiStreamPuller {
    pub(crate) fn new(
        urp: &StreamDecodeRequest,
        upstream_resp: reqwest::Response,
        started_at: Option<std::time::Instant>,
        runtime_metrics: Option<Arc<Mutex<StreamRuntimeMetrics>>>,
        idle_timeout_ms: u64,
    ) -> Self {
        Self(SseFramePuller::new(
            framing::into_sse(upstream_resp),
            idle_timeout_ms,
            GeminiStreamState::new(urp, EventTx::local(), started_at, runtime_metrics),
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
pub(crate) async fn stream_gemini_to_urp_events(
    urp: &StreamDecodeRequest,
    upstream_resp: reqwest::Response,
    tx: tokio::sync::mpsc::Sender<crate::urp::UrpStreamEvent>,
    started_at: Option<std::time::Instant>,
    runtime_metrics: Option<Arc<Mutex<StreamRuntimeMetrics>>>,
    idle_timeout_ms: u64,
) -> AppResult<()> {
    stream_gemini_to_urp_events_tx(
        urp,
        upstream_resp,
        EventTx::Plain(tx),
        started_at,
        runtime_metrics,
        idle_timeout_ms,
    )
    .await
}

pub(super) async fn stream_gemini_to_urp_events_tx(
    urp: &StreamDecodeRequest,
    upstream_resp: reqwest::Response,
    tx: EventTx,
    started_at: Option<std::time::Instant>,
    runtime_metrics: Option<Arc<Mutex<StreamRuntimeMetrics>>>,
    idle_timeout_ms: u64,
) -> AppResult<()> {
    let mut state = GeminiStreamState::new(urp, tx, started_at, runtime_metrics);
    let mut stream = Frames::new(framing::into_sse(upstream_resp), idle_timeout_ms, false);
    loop {
        let event = match stream.next().await {
            Ok(Some(event)) => event,
            Ok(None) => break,
            Err(SseError::Idle(_)) if state.completed() => break,
            Err(error) => {
                state.flush_visible_output_bytes().await;
                return Err(error.into_app());
            }
        };
        match state.on_sse_data(event.data).await? {
            Flow::Continue => {}
            Flow::Done => break,
        }
    }
    state.finish().await
}
