//! Upstream Chat Completions SSE stream to URP stream events.

mod chunk;
mod content;
mod details;
mod errors;
mod reasoning;
mod state;
mod terminal;
#[cfg(test)]
mod tests;
mod text;
mod tool_calls;

use super::{EventTx, StreamDecodeContext, StreamDecodeRequest};
use crate::error::AppResult;
use crate::payload::sse::Frames;
use crate::urp::UrpStreamEvent;
use crate::urp::stream_metrics::{StreamChunkMetrics, record_stream_chunk_metrics};
use state::{ChatStreamState, Flow};

/// Pull-based Chat Completions stream decoder that runs directly on the
/// caller's task without spawning an intermediate decoder task or channel.
pub(crate) struct ChatStreamPuller {
    frames: Frames,
    state: ChatStreamState,
    done: bool,
    flushed: bool,
}

impl ChatStreamPuller {
    pub(crate) fn new(
        urp: &StreamDecodeRequest,
        upstream_resp: reqwest::Response,
        context: StreamDecodeContext,
    ) -> Self {
        Self {
            frames: Frames::new(upstream_resp, context.idle_timeout_ms, false),
            state: ChatStreamState::new(
                urp,
                EventTx::local(),
                context.started_at,
                context.runtime_metrics,
                context.chat_wire_paths,
            ),
            done: false,
            flushed: false,
        }
    }

    pub(crate) async fn flush_metrics(&mut self) {
        if self.flushed {
            return;
        }
        self.flushed = true;
        let visible_output_bytes = std::mem::take(&mut self.state.pending_visible_output_bytes);
        if visible_output_bytes > 0 {
            record_stream_chunk_metrics(
                &self.state.runtime_metrics,
                StreamChunkMetrics {
                    visible_output_bytes,
                    ..StreamChunkMetrics::default()
                },
            )
            .await;
        }
    }

    pub(crate) async fn next(&mut self) -> AppResult<Option<UrpStreamEvent>> {
        loop {
            if let Some(event) = self.state.tx.pop_local() {
                return Ok(Some(event));
            }
            if self.done {
                self.flush_metrics().await;
                return Ok(None);
            }
            match self.frames.next().await {
                Ok(Some(event)) => match self.state.on_sse_event(event).await {
                    Ok(Flow::Continue) => {}
                    Ok(Flow::Done) => {
                        self.done = true;
                        let res = self.state.finish().await;
                        self.flush_metrics().await;
                        res?;
                    }
                    Ok(Flow::Stop) => {
                        self.done = true;
                        self.flush_metrics().await;
                    }
                    Err(err) => {
                        self.done = true;
                        self.flush_metrics().await;
                        return Err(err);
                    }
                },
                Ok(None) => {
                    self.done = true;
                    let res = self.state.finish().await;
                    self.flush_metrics().await;
                    res?;
                }
                Err(error) => {
                    self.done = true;
                    self.flush_metrics().await;
                    return Err(error.into_app());
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) async fn stream_chat_to_urp_events(
    urp: &StreamDecodeRequest,
    upstream_resp: reqwest::Response,
    tx: tokio::sync::mpsc::Sender<crate::urp::UrpStreamEvent>,
    context: StreamDecodeContext,
) -> AppResult<()> {
    stream_chat_to_urp_events_tx(urp, upstream_resp, EventTx::Plain(tx), context).await
}

pub(super) async fn stream_chat_to_urp_events_tx(
    urp: &StreamDecodeRequest,
    upstream_resp: reqwest::Response,
    tx: EventTx,
    context: StreamDecodeContext,
) -> AppResult<()> {
    let mut state = ChatStreamState::new(
        urp,
        tx,
        context.started_at,
        context.runtime_metrics,
        context.chat_wire_paths,
    );
    let result = decode_events(&mut state, upstream_resp, context.idle_timeout_ms).await;
    // Visible output bytes ride along with the next event's single metrics lock; whatever is
    // still pending when decoding stops (on any exit path) is flushed here.
    record_stream_chunk_metrics(
        &state.runtime_metrics,
        StreamChunkMetrics {
            visible_output_bytes: state.pending_visible_output_bytes,
            ..StreamChunkMetrics::default()
        },
    )
    .await;
    result
}

async fn decode_events(
    state: &mut ChatStreamState,
    upstream_resp: reqwest::Response,
    idle_timeout_ms: u64,
) -> AppResult<()> {
    let mut stream = Frames::new(upstream_resp, idle_timeout_ms, false);
    while let Some(event) = stream.next().await.map_err(|error| error.into_app())? {
        let flow = state.on_sse_event(event).await?;
        match flow {
            Flow::Continue => {}
            Flow::Done => break,
            Flow::Stop => return Ok(()),
        }
    }
    state.finish().await
}
