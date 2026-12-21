//! Per-turn first-frame timing between explicitly configured Responses WS peers.
use super::UpstreamWsTarget;
use crate::urp::stream_metrics::StreamRuntimeMetrics;
use serde_json::{Value, json};
use std::sync::{Arc, OnceLock};
use std::time::Instant;
use tokio::sync::Mutex;

const HEADER: &str = "x-monoize-ttfb";
const VERSION: &str = "v1";

/// The static channel opt-in is available before selecting a pooled socket.
/// Never infer peer status from a client-supplied request header.
pub(crate) fn is_peer_header(name: &str, value: &str) -> bool {
    name.eq_ignore_ascii_case(HEADER) && value == VERSION
}

#[derive(Default)]
pub(crate) struct TurnTiming(OnceLock<(Instant, u64)>);

impl TurnTiming {
    pub(super) fn requested(headers: &axum::http::HeaderMap) -> Option<Self> {
        (headers.get(HEADER)? == VERSION).then(Self::default)
    }

    pub(crate) fn record(&self, start: Instant, first_ms: Option<u64>) {
        if let Some(ms) = first_ms {
            let _ = self.0.set((start, ms));
        }
    }

    // Piggyback on the first committed envelope. No early frame, new sequence
    // number, or response ID is observable while a retry is still possible.
    pub(crate) fn attach(&self, event: &mut Value) {
        if let Some(&(start, upstream_ms)) = self.0.get() {
            let elapsed_ms = start.elapsed().as_millis() as u64;
            event[HEADER] = json!({
                "upstream_ms": upstream_ms,
                "buffered_ms": elapsed_ms.saturating_sub(upstream_ms),
            });
        }
    }
}

pub(super) struct PeerTiming {
    started_at: Instant,
    metrics: Arc<Mutex<StreamRuntimeMetrics>>,
}

impl PeerTiming {
    pub(super) fn for_target(
        target: &UpstreamWsTarget,
        started_at: Instant,
        metrics: Arc<Mutex<StreamRuntimeMetrics>>,
    ) -> Option<Self> {
        let enabled =
            |headers: &[(String, String)]| headers.iter().any(|(k, v)| is_peer_header(k, v));
        (enabled(&target.static_headers) && enabled(&target.headers)).then_some(Self {
            started_at,
            metrics,
        })
    }

    pub(super) async fn consume(
        self,
        event: &mut Value,
        text: &mut String,
        sent_at: tokio::time::Instant,
    ) {
        let Some(report) = event.as_object_mut().and_then(|m| m.shift_remove(HEADER)) else {
            return;
        };
        let elapsed = self.started_at.elapsed().as_millis() as u64;
        *text = serde_json::to_string(event).expect("WebSocket event JSON");
        let Some((first, held)) = report["upstream_ms"]
            .as_u64()
            .zip(report["buffered_ms"].as_u64())
        else {
            return;
        };
        // Peers need no shared clock. Never discount local setup, prior
        // attempts, or the transit time in either direction.
        let flight = sent_at.elapsed().as_millis() as u64;
        if first
            .checked_add(held)
            .is_none_or(|ms| ms > flight.min(elapsed))
        {
            return;
        }
        let corrected = elapsed - held;
        let mut metrics = self.metrics.lock().await;
        // A metadata event may already have reached the decoder.
        metrics.ttfb_ms = Some(metrics.ttfb_ms.map_or(corrected, |ms| ms.min(corrected)));
        metrics::histogram!("monoize_responses_ws_peer_buffer_seconds")
            .record(held as f64 / 1000.0);
    }
}
