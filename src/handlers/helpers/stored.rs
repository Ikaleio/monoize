//! Stored continuation of HTTP Responses tries.

use super::*;
use crate::upstream_websocket::{
    DispatchTransport, StoredParent, StoredScope, StoredTurn, UpstreamDispatch,
};

/// The stored continuation of one try and how it sent its input.
#[derive(Default)]
pub(in crate::handlers) struct TryContinuation {
    /// Indexed once the response completes.
    pub(in crate::handlers) stored: Option<StoredTurn>,
    /// Set for a Responses upstream only.
    pub(in crate::handlers) dispatch: Option<UpstreamDispatch>,
}

/// Measures an HTTP try on a Responses Channel with stored continuation.
pub(in crate::handlers) fn measure_stored_turn(
    auth: &crate::auth::AuthResult,
    attempt: &MonoizeAttempt,
    body: &Value,
    transport: Option<crate::keyed_hash::Digest>,
    metadata: Option<crate::keyed_hash::Digest>,
    cached_prefix: Option<&crate::upstream_websocket::CachedInputPrefix>,
) -> Option<StoredTurn> {
    if attempt.provider_type != ProviderType::Responses || !attempt.responses.store_continuation {
        return None;
    }
    let base_url = attempt.upstream_base_url();
    let scope = StoredScope {
        auth,
        transport,
        policy: crate::handlers::nonstream::continuation_policy(attempt, &attempt.logical_model),
        channel_id: &attempt.channel_id,
        base_url: &base_url,
        api_key: &attempt.api_key,
    };
    StoredTurn::measure(body, attempt.responses, scope, metadata, cached_prefix)
}

/// The sends of one HTTP try that may continue from a stored parent. When
/// the upstream no longer holds the parent, the complete request follows once
/// within the same attempt:
///
/// ```ignore
/// let mut sends = StoredSends::new(responses, stored, body);
/// let reply = loop {
///     let reply = send(sends.body()).await;
///     if !sends.resend(rejected(&reply)) {
///         break reply;
///     }
/// };
/// ```
pub(in crate::handlers) struct StoredSends {
    continuation: TryContinuation,
    next: Option<Value>,
    parent: Option<StoredParent>,
}

impl StoredSends {
    pub(in crate::handlers) fn new(
        responses: bool,
        stored: Option<StoredTurn>,
        mut body: Value,
    ) -> Self {
        let parent = stored
            .as_ref()
            .and_then(|turn| turn.continue_from_parent(&mut body));
        let dispatch = match &parent {
            Some(parent) => Some(parent.dispatch()),
            None => responses.then(|| UpstreamDispatch::new(DispatchTransport::Http, None)),
        };
        Self {
            continuation: TryContinuation { stored, dispatch },
            next: Some(body),
            parent,
        }
    }

    /// The body of the next send.
    pub(in crate::handlers) fn body(&mut self) -> Value {
        self.next.take().expect("one body per send")
    }

    /// Whether the complete request follows because the last send's parent
    /// was `rejected`.
    pub(in crate::handlers) fn resend(&mut self, rejected: bool) -> bool {
        let Some(parent) = self.parent.take() else {
            return false;
        };
        let input = if rejected { "replayed" } else { "delta" };
        metrics::counter!("monoize_responses_http_stored_total", "input" => input).increment(1);
        if !rejected {
            return false;
        }
        let dispatch = &mut self.continuation.dispatch;
        *dispatch = dispatch.map(UpstreamDispatch::replayed);
        self.next = Some(parent.rejected());
        true
    }

    pub(in crate::handlers) fn finish(self) -> TryContinuation {
        self.continuation
    }
}

/// Indexes the response of a stored HTTP try. `output` holds the decoded
/// output before response transforms.
pub(in crate::handlers) fn record_stored_response(
    stored: Option<StoredTurn>,
    downstream: DownstreamProtocol,
    response_id: &str,
    status: Option<urp::ResponseStatus>,
    output: &[urp::Node],
) {
    let Some(stored) = stored else {
        return;
    };
    if matches!(
        status,
        Some(urp::ResponseStatus::Completed | urp::ResponseStatus::Incomplete)
    ) {
        let same_family = downstream.is_same_family(ProviderType::Responses);
        stored.record(response_id, output, same_family);
    }
}

pub(in crate::handlers) fn rejects_stored_parent(error: &UpstreamCallError) -> bool {
    crate::upstream_websocket::rejects_parent(error.code.as_deref())
}
