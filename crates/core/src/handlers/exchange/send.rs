//! Sends a prepared request and takes the first sign of an answer.

use super::capture::describe;
use super::errors::{Failure, call_failure};
use super::prepare::Prepared;
use super::shaping::Shaper;
use super::socket::Socket;
use super::*;
use crate::capture::{self, AttemptRecorder};
use crate::error::ForwardedHeaders;
use crate::upstream::reader::Source;
use crate::upstream::{FailureResponse, FormBody, JsonBody};
use crate::upstream_websocket::{CachedInputPrefix, ResponsesWsTurnState};
use crate::urp::codec::images::Body;

pub(super) enum Reply {
    Body(Value),
    Events(Box<EventReader>),
    Opened(gate::Opened),
}

/// An upstream that took the request, with everything that its answer needs.
pub(super) struct Arrival {
    pub(super) headers: ForwardedHeaders,
    pub(super) response: FailureResponse,
    /// The model name that the upstream got.
    pub(super) model: String,
    pub(super) shaper: Shaper,
    /// Until the attempt ended.
    pub(super) tap: Option<AttemptRecorder>,
    pub(super) continuation: TryContinuation,
    /// The turn on a Responses socket that carries the answer.
    pub(super) turn: Option<Arc<ResponsesWsTurnState>>,
    /// The size of the complete request, to estimate the usage of an answer without one.
    pub(super) sent_bytes: usize,
    /// No upstream takes part, see [`Socket::Local`].
    pub(super) is_local: bool,
}

/// The parts of an HTTP request around its body.
pub(super) struct Envelope {
    pub(super) path: String,
    pub(super) headers: Vec<(String, String)>,
    pub(super) is_stream: bool,
}

impl Call {
    pub(super) async fn send(
        &mut self,
        slot: &mut AttemptSlot,
        attempts: &mut AttemptDriver,
        prepared: Prepared,
        record: &dyn RequestRecord,
    ) -> Result<(Arrival, Reply), Failure> {
        let attempt = &mut slot.attempt;
        let Prepared {
            body,
            path,
            model,
            is_stream,
            cached_prefix,
            replay,
            shaper,
            tap,
        } = prepared;
        let mut headers = match &body {
            Body::Json { value, .. } => attempt_extra_headers(attempt, value),
            Body::Form(_) => attempt_extra_headers(attempt, &Value::Null),
        };
        if is_stream && self.commit.is_none() {
            // The client accepts JSON, but the upstream is going to stream.
            strip_client_wire_accept(attempt, &mut headers);
        }
        if slot.position.attempt_number == 1 {
            metrics::histogram!("monoize_post_receive_prep_seconds")
                .record(self.started_at.elapsed().as_secs_f64());
        }
        let envelope = Envelope {
            path,
            headers,
            is_stream,
        };
        let mut arrival = Arrival {
            headers: ForwardedHeaders::new(),
            response: FailureResponse::default(),
            model,
            shaper,
            tap,
            continuation: TryContinuation::default(),
            turn: None,
            sent_bytes: 0,
            is_local: false,
        };
        let tap = arrival.tap.clone();
        let sent = self.exchange(attempt, &mut arrival, &envelope, body, cached_prefix);
        let mut result = capture::during(tap, sent).await;
        // A WebSocket accepts the create in a frame, not at the HTTP handshake. Keep the
        // prepared history until that decision, for both streaming and whole downstreams.
        if replay.is_some()
            && arrival.turn.is_some()
            && let Ok(reply) = result
        {
            result = self
                .open_stream(attempt, &mut arrival, reply, record)
                .await
                .map(Reply::Opened);
        }
        if let Err(failure) = &mut result
            && failure.rejects_reasoning
            && let Some(request) = replay
            && self.commit.as_ref().is_none_or(StreamCommit::pending)
            && !self.is_gone()
            && is_attempt_channel_healthy(&self.state, attempt).await
        {
            self.retried_reasoning = true;
            failure.error.internal_message =
                Some("The upstream rejected hidden reasoning. Retrying without it.".to_owned());
            attempts.negotiate(slot, &failure.error, self.mask);
            let tap = arrival.tap.clone();
            let retry = self.retry_reasoning(&mut slot.attempt, &mut arrival, &envelope, *request);
            result = capture::during(tap, retry).await;
        }
        match result {
            Ok(reply) => Ok((arrival, reply)),
            Err(failure) => {
                arrival.end_recording(Some(describe(&failure.error)));
                Err(failure)
            }
        }
    }

    async fn retry_reasoning(
        &self,
        attempt: &mut MonoizeAttempt,
        arrival: &mut Arrival,
        envelope: &Envelope,
        mut request: Request,
    ) -> Result<Reply, Failure> {
        let mut losses = urp::Losses::default();
        urp::compat::request::drop_reasoning(&mut request, &mut losses, |_| true);
        let (body, prefix) = self.encode(attempt, request, &mut losses)?;
        if let Some(turn) = arrival.turn.take() {
            turn.wait_feeders().await;
            return self
                .exchange(attempt, arrival, envelope, body, prefix)
                .await;
        }
        self.post(attempt, arrival, envelope, body, prefix.as_ref())
            .await
    }

    async fn exchange(
        &self,
        attempt: &mut MonoizeAttempt,
        arrival: &mut Arrival,
        envelope: &Envelope,
        body: Body,
        prefix: Option<CachedInputPrefix>,
    ) -> Result<Reply, Failure> {
        let (operation, value) = match body {
            Body::Json { operation, value } => (operation, value),
            form => return self.post(attempt, arrival, envelope, form, None).await,
        };
        let headers = &envelope.headers;
        let socket = self.open_socket(attempt, arrival, value, headers, prefix.as_ref());
        match Box::pin(socket).await? {
            Socket::Open(reader) => Ok(Reply::Events(reader)),
            Socket::Local(reader) => {
                arrival.is_local = true;
                Ok(Reply::Events(reader))
            }
            Socket::Unused(value) => {
                let body = Body::Json { operation, value };
                self.post(attempt, arrival, envelope, body, prefix.as_ref())
                    .await
            }
        }
    }

    async fn post(
        &self,
        attempt: &MonoizeAttempt,
        arrival: &mut Arrival,
        envelope: &Envelope,
        body: Body,
        prefix: Option<&CachedInputPrefix>,
    ) -> Result<Reply, Failure> {
        // The next channel can have another proxy.
        let http = client_http_for_attempt(&self.state, attempt).map_err(Failure::skip)?;
        let line = Line::new(&http, attempt, envelope);
        let sent = match body {
            Body::Form(fields) => {
                let form = FormBody::new(fields).map_err(|message| {
                    AppError::new(StatusCode::BAD_REQUEST, "invalid_request", message)
                })?;
                self.while_wanted(line.post_form(form)).await?
            }
            Body::Json { value, .. } => {
                let stored = measure_stored_turn(
                    &self.auth,
                    attempt,
                    &value,
                    self.sockets.transport,
                    self.sockets.metadata,
                    prefix,
                );
                self.while_wanted(self.post_json(&line, arrival, stored, value))
                    .await?
            }
        };
        match sent.map_err(|error| call_failure(error, attempt.provider_type, self.mask))? {
            Received::Whole(value, headers, response) => {
                arrival.headers = headers;
                arrival.response = response;
                Ok(Reply::Body(value))
            }
            Received::Stream(response) => {
                arrival.headers = upstream::forwarded_response_headers(response.headers());
                arrival.response = FailureResponse::from_http(&response);
                let idle_ms = attempt.runtime().stream_idle_timeout_ms.max(1);
                let source = Source::http(attempt.provider_type, response, idle_ms);
                let reader = self.reader(attempt, source, Arc::default());
                Ok(Reply::Events(Box::new(reader)))
            }
        }
    }

    /// Waits for an upstream that has not answered yet. What it did so far is unknown, so only
    /// [`DisconnectMode::Immediate`] gives up on it when the client leaves.
    pub(super) async fn while_wanted<T>(
        &self,
        call: impl Future<Output = T>,
    ) -> Result<T, Failure> {
        if self.on_disconnect != DisconnectMode::Immediate {
            return Ok(call.await);
        }
        let mut gone = self.gone.clone();
        tokio::select! {
            biased;
            answered = call => Ok(answered),
            _ = gone.wait_for(|gone| *gone) => Err(errors::client_gone().into()),
        }
    }

    /// Sends the news since a stored parent, and everything when the upstream forgot the parent.
    async fn post_json(
        &self,
        line: &Line<'_>,
        arrival: &mut Arrival,
        stored: Option<sockets::StoredTurn>,
        value: Value,
    ) -> Result<Received, UpstreamCallError> {
        if stored.is_some() {
            arrival.sent_bytes = crate::payload::expanded_json_len(&value);
        }
        let is_responses = line.provider_type == ProviderType::Responses;
        let mut sends = StoredSends::new(is_responses, stored, value);
        let sent = loop {
            let body = JsonBody::from_value(sends.body());
            arrival.sent_bytes = arrival.sent_bytes.max(body.byte_len());
            let sent = line.post_json(body).await;
            if !sends.resend(sent.as_ref().is_err_and(rejects_stored_parent)) {
                break sent;
            }
        };
        arrival.continuation = sends.finish();
        sent
    }

    pub(super) fn reader(
        &self,
        attempt: &MonoizeAttempt,
        source: Source,
        first_frame: Arc<crate::upstream::reader::FirstFrame>,
    ) -> EventReader {
        let decoder = codecs::stream_decoder(attempt.provider_type.wire());
        let decoder = match codecs::named_paths(attempt) {
            Some(paths) => Box::new(codecs::NamedDecoder { paths, decoder }),
            None => decoder,
        };
        EventReader::new(source, decoder, self.started_at, first_frame)
            .until_gone(self.gone.clone(), self.on_disconnect)
    }
}

impl Arrival {
    /// Reads a complete body, which can be an error in spite of its status.
    pub(super) fn decode(
        &mut self,
        attempt: &MonoizeAttempt,
        mut body: Value,
        mask: bool,
    ) -> Result<Response, Failure> {
        if let Some(paths) = codecs::named_paths(attempt) {
            paths.apply(&mut body);
        }
        let decoded = codecs::decode_response(attempt.provider_type.wire(), body);
        let response = decoded.map_err(|error| {
            let mut error = AppError::new(
                StatusCode::BAD_GATEWAY,
                "invalid_upstream_response",
                error.to_string(),
            );
            error.actual_upstream_status = self.response.status();
            let class = classify_retryable_app_failure(&error);
            Failure::new(error, class)
        })?;
        match errors::hidden_error(attempt.provider_type, &response) {
            Some(error) => Err(errors::reported_failure(&error, self.response, mask)),
            None => Ok(response),
        }
    }
}

enum Received {
    Whole(Value, ForwardedHeaders, FailureResponse),
    Stream(reqwest::Response),
}

/// The way to one endpoint of a channel.
struct Line<'a> {
    http: &'a reqwest::Client,
    provider: ProviderConfig,
    provider_type: ProviderType,
    api_key: &'a str,
    envelope: &'a Envelope,
    timeout_ms: u64,
}

impl<'a> Line<'a> {
    fn new(http: &'a reqwest::Client, attempt: &'a MonoizeAttempt, envelope: &'a Envelope) -> Self {
        let timeout_ms = match envelope.is_stream {
            // Only the headers of a stream are waited for. A model can think for long before them.
            true => attempt.request_timeout_ms.saturating_mul(10).max(600_000),
            false => attempt.request_timeout_ms,
        };
        Self {
            http,
            provider: build_channel_provider_config(attempt),
            provider_type: attempt.provider_type,
            api_key: &attempt.api_key,
            envelope,
            timeout_ms,
        }
    }

    async fn post_json(&self, body: JsonBody) -> Result<Received, UpstreamCallError> {
        let Envelope { path, headers, .. } = self.envelope;
        if self.envelope.is_stream {
            let sent = upstream::call_upstream_raw_with_timeout_and_headers(
                self.http,
                &self.provider,
                self.api_key,
                path,
                body,
                self.timeout_ms,
                headers,
            );
            return sent.await.map(Received::Stream);
        }
        let sent = upstream::call_upstream_json_with_response_headers(
            self.http,
            &self.provider,
            self.api_key,
            path,
            body,
            self.timeout_ms,
            headers,
        );
        let (value, headers, response) = sent.await?;
        Ok(Received::Whole(value, headers, response))
    }

    async fn post_form(&self, form: FormBody) -> Result<Received, UpstreamCallError> {
        let Envelope { path, headers, .. } = self.envelope;
        if self.envelope.is_stream {
            let sent = upstream::call_upstream_multipart_with_timeout_and_headers(
                self.http,
                &self.provider,
                self.api_key,
                path,
                form,
                self.timeout_ms,
                headers,
            );
            return sent.await.map(Received::Stream);
        }
        let sent = upstream::call_upstream_multipart_json_with_timeout_and_headers(
            self.http,
            &self.provider,
            self.api_key,
            path,
            form,
            self.timeout_ms,
            headers,
        );
        let (value, headers, response) = sent.await?;
        Ok(Received::Whole(value, headers, response))
    }
}
