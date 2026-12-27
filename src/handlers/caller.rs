//! The sender of a request, and what every entry point does before an upstream is asked.

use super::*;
use crate::request_capture::{CaptureDownstreamProtocol, Recorder};
use crate::upstream_websocket::ResponsesWsTurn;
use crate::urp::compat;
use tokio::sync::watch;

/// The client and everything that came with its request.
pub(super) struct Caller {
    pub(super) state: AppState,
    pub(super) auth: crate::auth::AuthResult,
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
        state: AppState,
        auth: crate::auth::AuthResult,
        client: DownstreamProtocol,
        headers: HeaderMap,
        request_id: Option<String>,
    ) -> Self {
        Self {
            max_multiplier: resolve_max_multiplier_header(&headers, &auth),
            request_ip: extract_client_ip(&headers),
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
        self.start_capture(self.client.into(), is_stream, || body.clone())
            .await;
    }

    /// Finds the sessions that the request belongs to. The clock of the request starts here,
    /// because the time of the upload is not ours.
    pub(super) fn identify(&mut self, members: Option<&Map<String, Value>>) {
        self.started_at = Instant::now();
        self.auth.client_session_ids = crate::client_sessions::collect(&self.headers, members);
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
        let captures = &self.state.request_capture;
        let request_id = self.request_id.as_deref();
        self.capture = captures
            .record(&self.auth, request_id, protocol, is_stream)
            .await;
    }

    /// Settles which model the client means and whether it may use it, and reads the history of
    /// the client back from the form that this gateway gave it.
    pub(super) async fn accept(&self, incoming: &mut Incoming) -> AppResult<()> {
        let config = self.state.request_config();
        if self.client == DownstreamProtocol::Urp
            && let Some(origin) = &config.client_wire
        {
            origin.describe(incoming);
        }
        let request = &mut incoming.request;
        apply_configured_model_redirects_to_model(&self.state, &mut request.model, &self.auth);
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
