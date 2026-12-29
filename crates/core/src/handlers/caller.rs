//! The sender of a request, and what every entry point does before an upstream is asked.

use super::*;
use crate::capture::{CaptureDownstreamProtocol, Recorder};
use crate::monoize_routing::redirects::RequestKind;
use crate::upstream_websocket::ResponsesWsTurn;
use crate::urp::compat;
use tokio::sync::watch;

/// The client and everything that came with its request.
pub(super) struct Caller {
    pub(super) state: Gateway,
    pub(super) auth: crate::auth::AuthResult,
    pub(super) kind: Option<RequestKind>,
    pub(super) client: DownstreamProtocol,
    pub(super) headers: HeaderMap,
    pub(super) max_multiplier: Option<Multiplier>,
    pub(super) request_id: Option<String>,
    pub(super) request_ip: Option<String>,
    pub(super) capture: Option<Recorder>,
    pub(super) started_at: Instant,
    pub(super) turn: Option<ResponsesWsTurn>,
    /// Turns true when the connection of the client is gone.
    pub(super) gone: watch::Sender<bool>,
}

impl Caller {
    pub(super) fn new(
        state: Gateway,
        auth: crate::auth::AuthResult,
        client: DownstreamProtocol,
        headers: HeaderMap,
        request_id: Option<String>,
    ) -> Self {
        Self {
            max_multiplier: resolve_max_multiplier_header(&headers, &auth),
            request_ip: extract_client_ip(&headers),
            kind: None,
            state,
            auth,
            client,
            headers,
            request_id,
            capture: None,
            started_at: Instant::now(),
            turn: None,
            gone: watch::Sender::new(false),
        }
    }

    /// Takes note of a JSON body before its codec consumes it.
    pub(super) async fn receive(&mut self, body: &Value, is_stream: bool) {
        self.identify(body.as_object());
        // Counting endpoints call identify, not receive. A token count can carry an
        // auxiliary header but must describe the conversation's model.
        self.kind = match self.client {
            DownstreamProtocol::AnthropicMessages => self
                .headers
                .get("x-claude-code-request-class")
                .and_then(|v| match v.as_bytes() {
                    b"subagent" => Some(RequestKind::Subagent),
                    b"compaction" => Some(RequestKind::Compaction),
                    b"auxiliary" => Some(RequestKind::Auxiliary),
                    _ => None,
                }),
            DownstreamProtocol::Gemini => body
                .get("labels")
                .and_then(|labels| labels.get("subagent_type"))
                .and_then(Value::as_str)
                .filter(|name| !name.is_empty())
                .map(|_| RequestKind::Subagent),
            _ => None,
        };
        self.start_capture(self.client.into(), is_stream, || body.clone())
            .await;
    }

    /// Finds the sessions that the request belongs to. The clock of the request starts here,
    /// because the time of the upload is not ours.
    pub(super) fn identify(&mut self, members: Option<&Map<String, Value>>) {
        self.started_at = Instant::now();
        let hints = crate::client_sessions::collect(&self.headers, members);
        self.auth.client_session_ids = hints.ids;
        if self.client == DownstreamProtocol::Responses {
            self.kind = hints.responses_kind;
        }
    }

    /// Starts a capture when one is due. Only then `body` runs, which copies the request.
    pub(super) async fn start_capture(
        &mut self,
        protocol: CaptureDownstreamProtocol,
        is_stream: bool,
        body: impl FnOnce() -> Value,
    ) {
        self.open_capture(protocol, is_stream).await;
        if let Some(capture) = &self.capture {
            capture.client_request(&self.headers, body());
        }
    }

    /// Leaves the request to the caller, who has to record it.
    pub(super) async fn open_capture(
        &mut self,
        protocol: CaptureDownstreamProtocol,
        is_stream: bool,
    ) {
        let request_id = self.request_id.as_deref();
        self.capture = self
            .state
            .start_wire_capture(&self.auth, request_id, protocol, is_stream)
            .await;
    }

    /// Settles which model the client means and whether it may use it, and reads the history of
    /// the client back from the form that this gateway gave it.
    pub(super) async fn accept(&mut self, incoming: &mut Incoming) -> AppResult<()> {
        let config = self.state.request_config();
        if self.client == DownstreamProtocol::Urp
            && let Some(origin) = &config.client_wire
        {
            origin.describe(incoming);
        }
        let request = &mut incoming.request;
        // Hosted search has its own selection. A background model must not silently
        // take over a search, and a native checkpoint belongs to its issuing model.
        let kind = match self.kind {
            Some(RequestKind::Auxiliary) if request.tools.iter().any(compat::is_search) => None,
            _ if matches!(
                request.compaction,
                Some(urp::Compact::Now { .. } | urp::Compact::Window)
            ) =>
            {
                None
            }
            kind => kind,
        };
        apply_configured_model_redirects_to_model(
            &self.state,
            &mut request.model,
            &mut self.auth,
            kind,
        );
        if self.auth.requested_model.is_some() {
            incoming.shown_model = None;
        }
        ensure_model_allowed(&self.auth, &request.model)?;
        resolve_model_suffix(&self.state, request).await?;
        let wire = compat::wire::resolve_client_wire_for_request(
            &config.runtime.global_downstream_wire,
            &self.auth.downstream_wire,
            &request.model,
        );
        compat::client::read(request, &wire);
        Ok(())
    }
}
