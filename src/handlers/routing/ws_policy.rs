//! Responses WebSocket Channel eligibility: the named-stream route policy and the
//! remembered `websocket_supported` capability.

use super::*;
use crate::monoize_routing::{ResponsesDialect, ResponsesNamedStreams, ResponsesTransport};

/// How a downstream Responses WebSocket turn restricts its candidate Channels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ResponsesWsRoutePolicy {
    /// HTTP, SSE, JSON, and default-lane turns of an `auto` API key.
    #[default]
    None,
    /// Every turn of a `force_named` API key: only Channels that preserve named streams.
    ForceNamed,
    /// A named-lane turn of an `auto` API key: Channels that reject named streams drop out.
    AutoNamed,
}

/// Removes the attempts that `policy` excludes. A policy that excludes every candidate
/// rejects the request before any upstream dial.
pub(super) fn retain_named_stream_attempts(
    policy: ResponsesWsRoutePolicy,
    attempts: &mut Vec<MonoizeAttempt>,
) -> AppResult<()> {
    let (code, message) = match policy {
        ResponsesWsRoutePolicy::None => return Ok(()),
        ResponsesWsRoutePolicy::ForceNamed => {
            attempts.retain(|attempt| {
                attempt.provider_type == ProviderType::Responses
                    && attempt.responses.dialect == ResponsesDialect::Standard
                    && attempt.responses.transport != ResponsesTransport::Http
                    && attempt.responses.named_streams == ResponsesNamedStreams::Preserve
            });
            (
                "named_streams_not_supported",
                "No enabled Responses WebSocket channel supports preserved named streams for this model.",
            )
        }
        ResponsesWsRoutePolicy::AutoNamed => {
            attempts.retain(|attempt| {
                attempt.provider_type != ProviderType::Responses
                    || attempt.responses.named_streams != ResponsesNamedStreams::Reject
            });
            (
                "named_streams_rejected",
                "Upstream channels reject named WebSocket streams for this model.",
            )
        }
    };
    if attempts.is_empty() {
        return Err(AppError::new(StatusCode::BAD_REQUEST, code, message)
            .with_type("invalid_request_error"));
    }
    Ok(())
}

pub(crate) fn effective_websocket_supported(
    state: &AppState,
    channel: &crate::monoize_routing::MonoizeChannel,
) -> Option<bool> {
    channel.websocket_supported.or_else(|| {
        state
            .websocket_supported_overlay
            .get(&channel.id)
            .map(|value| *value)
    })
}

pub(in crate::handlers) async fn remember_websocket_supported(
    state: &AppState,
    attempt: &mut MonoizeAttempt,
    supported: bool,
) {
    if attempt.websocket_supported.is_some() {
        return;
    }
    if state.db.is_none() || state.node.is_replica() {
        let mut inserted_false = false;
        let remembered = *state
            .websocket_supported_overlay
            .entry(attempt.channel_id.clone())
            .or_insert_with(|| {
                inserted_false = !supported;
                supported
            });
        attempt.websocket_supported = Some(remembered);
        if inserted_false {
            state.refresh_responses_ws_pool().await;
        }
        return;
    }
    match state
        .monoize_store
        .remember_channel_websocket_supported(&attempt.channel_id, supported)
        .await
    {
        Ok(true) => {
            {
                let _health = state.channel_health.lock().unwrap();
                let previous = state
                    .routing_config_revision
                    .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                if attempt.routing_config_revision == previous {
                    attempt.routing_config_revision = previous + 1;
                }
            }
            attempt.websocket_supported = Some(supported);
            if !supported {
                state.refresh_responses_ws_pool().await;
            }
        }
        Ok(false) => {
            attempt.websocket_supported = Some(supported);
        }
        Err(err) => {
            tracing::warn!(
                channel_id = %attempt.channel_id,
                error = %err,
                "failed to persist channel websocket_supported"
            );
            attempt.websocket_supported = Some(supported);
        }
    }
}
