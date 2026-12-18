//! Upstream OpenAI Responses stream decoding: SSE events, or JSON frames from an upstream
//! WebSocket, into URP stream events.

mod calls;
mod content;
mod errors;
mod frame;
mod images;
mod item;
mod items;
mod merge;
mod nodes;
mod reasoning;
mod state;
mod terminal;

use super::{EventTx, StreamDecodeRequest};
use crate::error::{AppError, AppResult};
use crate::payload::sse::{FrameData, Frames};
use crate::urp::UrpStreamEvent;
use crate::urp::stream_metrics::StreamRuntimeMetrics;
use axum::http::StatusCode;
use serde_json::Value;
use state::{Flow, ResponsesStreamDecoder};
use std::collections::{HashMap, VecDeque};
use std::pin::Pin;
use std::sync::Arc;
use std::task::Poll;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, mpsc};

enum ResponsesFrameSource {
    Sse(Frames),
    WsFrames(mpsc::Receiver<AppResult<(String, String)>>),
    LocalFrames(VecDeque<String>),
}

/// Pull-based OpenAI Responses stream decoder driving HTTP SSE, upstream WS
/// frames, or local warmup frames directly on the caller's task.
pub(crate) struct ResponsesStreamPuller {
    source: ResponsesFrameSource,
    decoder: ResponsesStreamDecoder,
    idle_timeout_ms: u64,
    idle_sleep: Option<Pin<Box<tokio::time::Sleep>>>,
    done: bool,
}

impl ResponsesStreamPuller {
    pub(crate) fn from_http(
        urp: &StreamDecodeRequest,
        pending_request_envelope_extra: Option<HashMap<String, Value>>,
        upstream_resp: reqwest::Response,
        started_at: Option<Instant>,
        runtime_metrics: Option<Arc<Mutex<StreamRuntimeMetrics>>>,
        idle_timeout_ms: u64,
    ) -> Self {
        Self {
            source: ResponsesFrameSource::Sse(Frames::new(upstream_resp, idle_timeout_ms, false)),
            decoder: ResponsesStreamDecoder::new(
                urp,
                pending_request_envelope_extra,
                EventTx::local(),
                started_at,
                runtime_metrics,
            ),
            idle_timeout_ms,
            idle_sleep: None,
            done: false,
        }
    }

    pub(crate) fn from_ws_frames(
        urp: &StreamDecodeRequest,
        pending_request_envelope_extra: Option<HashMap<String, Value>>,
        frames: mpsc::Receiver<AppResult<(String, String)>>,
        started_at: Option<Instant>,
        runtime_metrics: Option<Arc<Mutex<StreamRuntimeMetrics>>>,
        idle_timeout_ms: u64,
    ) -> Self {
        Self {
            source: ResponsesFrameSource::WsFrames(frames),
            decoder: ResponsesStreamDecoder::new(
                urp,
                pending_request_envelope_extra,
                EventTx::local(),
                started_at,
                runtime_metrics,
            ),
            idle_timeout_ms,
            idle_sleep: None,
            done: false,
        }
    }

    pub(crate) fn from_local_frames(
        urp: &StreamDecodeRequest,
        pending_request_envelope_extra: Option<HashMap<String, Value>>,
        local_frames: Vec<String>,
        started_at: Option<Instant>,
        runtime_metrics: Option<Arc<Mutex<StreamRuntimeMetrics>>>,
        idle_timeout_ms: u64,
    ) -> Self {
        Self {
            source: ResponsesFrameSource::LocalFrames(local_frames.into()),
            decoder: ResponsesStreamDecoder::new(
                urp,
                pending_request_envelope_extra,
                EventTx::local(),
                started_at,
                runtime_metrics,
            ),
            idle_timeout_ms,
            idle_sleep: None,
            done: false,
        }
    }

    pub(crate) async fn flush_metrics(&mut self) {
        self.decoder.flush_visible_output_bytes().await;
    }

    async fn next_ws_frame(
        rx: &mut mpsc::Receiver<AppResult<(String, String)>>,
        idle_sleep: &mut Option<Pin<Box<tokio::time::Sleep>>>,
        idle_timeout_ms: u64,
    ) -> AppResult<Option<(String, String)>> {
        let timeout = Duration::from_millis(idle_timeout_ms.max(1));
        let mut armed = false;
        std::future::poll_fn(|cx| {
            if let Poll::Ready(item) = rx.poll_recv(cx) {
                return Poll::Ready(match item {
                    None => Ok(None),
                    Some(Ok(frame)) => Ok(Some(frame)),
                    Some(Err(err)) => Err(err),
                });
            }
            if !armed {
                let deadline = tokio::time::Instant::now() + timeout;
                match idle_sleep {
                    Some(sleep) => sleep.as_mut().reset(deadline),
                    None => *idle_sleep = Some(Box::pin(tokio::time::sleep_until(deadline))),
                }
                armed = true;
            }
            if idle_sleep
                .as_mut()
                .expect("idle sleep armed")
                .as_mut()
                .poll(cx)
                .is_ready()
            {
                return Poll::Ready(Err(AppError::new(
                    StatusCode::GATEWAY_TIMEOUT,
                    "upstream_websocket_delivery_unknown",
                    format!("upstream stream idle for {idle_timeout_ms}ms without data"),
                )));
            }
            Poll::Pending
        })
        .await
    }

    pub(crate) async fn next(&mut self) -> AppResult<Option<UrpStreamEvent>> {
        loop {
            if let Some(event) = self.decoder.pop_local() {
                return Ok(Some(event));
            }
            if self.done {
                return Ok(None);
            }
            let frame = match &mut self.source {
                ResponsesFrameSource::Sse(frames) => match frames.next().await {
                    Ok(Some(frame)) => Some((frame.event, frame.data)),
                    Ok(None) => None,
                    Err(error) => {
                        self.done = true;
                        self.decoder.flush_visible_output_bytes().await;
                        return Err(error.into_app());
                    }
                },
                ResponsesFrameSource::WsFrames(rx) => {
                    match Self::next_ws_frame(rx, &mut self.idle_sleep, self.idle_timeout_ms).await
                    {
                        Ok(Some((event_name, data))) => Some((event_name, FrameData::from(data))),
                        Ok(None) => None,
                        Err(error) => {
                            self.done = true;
                            self.decoder.flush_visible_output_bytes().await;
                            return Err(error);
                        }
                    }
                }
                ResponsesFrameSource::LocalFrames(frames) => frames
                    .pop_front()
                    .map(|data| (String::new(), FrameData::from(data))),
            };
            let Some((event_name, data)) = frame else {
                self.done = true;
                self.decoder.finish().await;
                continue;
            };
            match self.decoder.on_frame(event_name, data).await {
                Flow::Continue => {}
                Flow::End => {
                    self.done = true;
                    self.decoder.finish().await;
                }
                Flow::Stop => {
                    self.done = true;
                    self.decoder.flush_visible_output_bytes().await;
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) async fn stream_responses_to_urp_events(
    urp: &StreamDecodeRequest,
    pending_request_envelope_extra: Option<HashMap<String, Value>>,
    upstream_resp: reqwest::Response,
    tx: mpsc::Sender<UrpStreamEvent>,
    started_at: Option<Instant>,
    runtime_metrics: Option<Arc<Mutex<StreamRuntimeMetrics>>>,
    idle_timeout_ms: u64,
) -> AppResult<()> {
    stream_responses_to_urp_events_tx(
        urp,
        pending_request_envelope_extra,
        upstream_resp,
        EventTx::Plain(tx),
        started_at,
        runtime_metrics,
        idle_timeout_ms,
    )
    .await
}

pub(super) async fn stream_responses_to_urp_events_tx(
    urp: &StreamDecodeRequest,
    pending_request_envelope_extra: Option<HashMap<String, Value>>,
    upstream_resp: reqwest::Response,
    tx: EventTx,
    started_at: Option<Instant>,
    runtime_metrics: Option<Arc<Mutex<StreamRuntimeMetrics>>>,
    idle_timeout_ms: u64,
) -> AppResult<()> {
    let mut frames = Frames::new(upstream_resp, idle_timeout_ms, false);
    let mut decoder = ResponsesStreamDecoder::new(
        urp,
        pending_request_envelope_extra,
        tx,
        started_at,
        runtime_metrics,
    );
    loop {
        if decoder.is_closed() {
            break;
        }
        let frame = match frames.next().await {
            Ok(Some(frame)) => frame,
            Ok(None) => break,
            Err(error) => {
                decoder.flush_visible_output_bytes().await;
                return Err(error.into_app());
            }
        };
        match decoder.on_frame(frame.event, frame.data).await {
            Flow::Continue => {}
            Flow::End => break,
            Flow::Stop => {
                decoder.flush_visible_output_bytes().await;
                return Ok(());
            }
        }
    }
    decoder.finish().await;
    Ok(())
}
