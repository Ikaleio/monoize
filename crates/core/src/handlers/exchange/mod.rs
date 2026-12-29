//! One client request from routing to delivery, whatever the protocols and whether it streams.
//!
//! An attempt prepares the request for one channel, sends it and waits for output. A failure up to
//! there moves the request to the next channel, because the client has seen nothing. Afterwards the
//! answer passes the rules, reaches the client, and the host gets a final report.

pub(super) mod capture;
pub(super) mod codecs;
mod commit;
mod count;
mod deliver;
mod errors;
mod frames;
mod gate;
mod prepare;
mod reasoning;
mod send;
mod settle;
mod shaping;
mod socket;

use super::*;
use crate::capture::{Reason, Recorder};
use crate::keyed_hash::Digest;
use crate::monoize_routing::DisconnectMode;
use crate::upstream::reader::{EventReader, Meter};
use crate::upstream_websocket::{self as sockets, ResponsesWsTurn};
use crate::urp::{Request, Response, Status, Transcript, compat::Searches};
pub(in crate::handlers) use codecs::{decode_error, encode_error};
pub(in crate::handlers) use commit::{
    Framing, Lifetime, OpenStream, StreamCommit, open_stream, stream_response, whole_response,
};
pub(in crate::handlers) use count::count_tokens;
use errors::Failure;
pub(in crate::handlers) use errors::{client_error, mask_error};
use send::{Arrival, Reply};
pub(in crate::handlers) use socket::continuation_policy;
use tokio::sync::watch;

/// What stays the same for every attempt.
struct Call {
    state: Gateway,
    auth: crate::auth::AuthResult,
    client: DownstreamProtocol,
    request_id: Option<String>,
    request_ip: Option<String>,
    capture: Option<Recorder>,
    started_at: Instant,
    turn: Option<ResponsesWsTurn>,
    /// Turns true when the client is gone, which `on_disconnect` answers.
    gone: watch::Receiver<bool>,
    on_disconnect: DisconnectMode,
    /// Present for a client that wants a stream.
    commit: Option<StreamCommit>,
    /// The request of the client without its conversation, for the encoder of the answer.
    controls: Request,
    /// The model name of the gateway, which the rules match.
    logical_model: String,
    /// The model name that the client knows.
    shown_model: String,
    gemini_v1: bool,
    gemini_array: bool,
    sockets: SocketIdentity,
    mask: bool,
    retried_reasoning: bool,
}

/// Hints that tell which upstream socket or stored parent belongs to the conversation. They come
/// from the request as the client sent it, before any rule.
#[derive(Default)]
struct SocketIdentity {
    transport: Option<Digest>,
    metadata: Option<Digest>,
}

/// A request with at least one channel, admitted by the host.
pub(in crate::handlers) struct Exchange {
    call: Call,
    /// Untouched, because every attempt changes it for its own channel. The last one takes it.
    request: Option<Request>,
    history: Option<responses_history::HistoryContext>,
    record: Box<dyn RequestRecord>,
    attempts: AttemptDriver,
}

fn admit_search(
    state: &Gateway,
    searches: Searches<'_>,
    attempts: &mut Vec<MonoizeAttempt>,
    surface: RouteSurface,
) -> AppResult<bool> {
    let required = surface == RouteSurface::RequiredSearch;
    let selected = searches.select(attempts, required, |attempt| {
        let target = urp::Target {
            protocol: attempt.provider_type.wire()?,
            dialect: attempt.chat_dialect,
        };
        Some((
            target,
            attempt.upstream_model.as_str(),
            &attempt.runtime().protocol_tool_rules,
        ))
    });
    if required {
        // A tripped channel still establishes capability. With no healthy routes left, let
        // normal exhaustion report a temporary outage, not a permanent search refusal.
        retain_healthy_attempts(state, attempts);
        if attempts.is_empty() {
            return Ok(true);
        }
    }
    selected.map_err(AppError::from)
}

impl Exchange {
    /// Finds the channels and admits the request. `None` for a warmup that no upstream can prepare:
    /// the connection of the client answers it alone, without a log entry or a charge.
    pub(in crate::handlers) async fn admit(
        caller: Caller,
        mut incoming: Incoming,
        commit: Option<StreamCommit>,
    ) -> AppResult<Option<Self>> {
        crate::media::check::request(&incoming.request).map_err(AppError::from)?;
        responses_history::refuse_conversation(&incoming.request)?;
        let session = extract_client_session_id(&caller.headers);
        let mut routing =
            build_routing_stub(&incoming.request, session.as_deref(), caller.max_multiplier);
        routing.responses_ws_policy = responses_ws_route_policy(caller.turn.as_ref());
        let searches = Searches::of(&incoming.request);
        let surface = if searches.required(incoming.request.tool_choice.as_ref()) {
            RouteSurface::RequiredSearch
        } else {
            RouteSurface::Generation
        };
        let mut attempts = build_attempts(&caller.state, &routing, &caller.auth, surface).await?;
        let sockets = SocketIdentity::of(&caller, session.as_deref(), &incoming.request, &attempts);
        attach_client_session_id(&mut attempts, session, Some(&incoming));
        let keep_search = admit_search(&caller.state, searches, &mut attempts, surface)?;
        if let Some(turn) = &caller.turn
            && !socket::admit_turn(turn, &mut attempts)?
        {
            return Ok(None);
        }
        bind_media_request_routes(&mut incoming.request, &mut attempts, caller.client)?;
        let turn = caller.turn.as_ref();
        let history = responses_history::HistoryContext::new(&caller.state, &incoming, turn);
        let call = Call::new(caller, &mut incoming, sockets, commit).await;
        // Responses echoes the caller's declarations even when no channel can use a tool.
        if !keep_search {
            Searches::omit(&mut incoming.request, false);
        }
        let warmup = call.turn.as_ref().is_some_and(|turn| turn.warmup);
        let record = call
            .state
            .request_config()
            .session
            .clone()
            .open(
                &call.auth,
                call.log_context(),
                &mut attempts,
                Some(&incoming.request),
                warmup,
            )
            .await?;
        Ok(Some(Self {
            call,
            request: Some(incoming.request),
            history,
            record,
            attempts: AttemptDriver::new(attempts),
        }))
    }

    /// The answer in one piece, with the headers that the client may see.
    pub(in crate::handlers) async fn whole(
        mut self,
    ) -> AppResult<(Value, crate::error::ForwardedHeaders)> {
        loop {
            let (slot, mut arrival, reply) = match self.reach().await {
                Ok(reached) => reached,
                Err(error) => return Err(self.give_up(error)),
            };
            let read = self.call.read_whole(&slot.attempt, &mut arrival, reply);
            match read.await {
                Ok((Some(response), meter)) => {
                    let finish = Box::pin(self.finish_whole(slot, arrival, response, meter));
                    return finish.await;
                }
                Ok((None, meter)) => {
                    self.settle_cut(slot, arrival, meter).await;
                    return Err(errors::client_gone());
                }
                Err(failure) => {
                    if let Err(error) = self.fail(slot, failure).await {
                        return Err(self.give_up(error));
                    }
                }
            }
        }
    }

    /// The answer in pieces. An error comes back with the sender, because the client may have to
    /// see it inside its stream.
    pub(in crate::handlers) async fn stream(
        mut self,
        tx: mpsc::Sender<Event>,
    ) -> Result<(), (AppError, mpsc::Sender<Event>)> {
        loop {
            let (slot, mut arrival, reply) = match self.reach().await {
                Ok(reached) => reached,
                Err(error) => return Err((self.give_up(error), tx)),
            };
            let opened =
                self.call
                    .open_stream(&slot.attempt, &mut arrival, reply, self.record.as_ref());
            match opened.await {
                Ok(opened) => {
                    Box::pin(self.deliver(slot.attempt, arrival, opened, tx)).await;
                    return Ok(());
                }
                Err(failure) => {
                    if let Err(error) = self.fail(slot, failure).await {
                        return Err((self.give_up(error), tx));
                    }
                }
            }
        }
    }

    /// The next channel that takes the request. What it answers can still turn out to be a failure.
    async fn reach(&mut self) -> AppResult<(AttemptSlot, Arrival, Reply)> {
        loop {
            // Nobody would read what another attempt answers.
            if self.call.is_gone() {
                return Err(errors::client_gone());
            }
            let Some(mut slot) = self.attempts.next(&self.call.state).await else {
                return Err(self
                    .attempts
                    .exhausted_error(&self.call.logical_model, self.call.client));
            };
            match Box::pin(self.dispatch(&mut slot)).await {
                Ok((arrival, reply)) => return Ok((slot, arrival, reply)),
                Err(failure) => self.fail(slot, failure).await?,
            }
        }
    }

    async fn dispatch(&mut self, slot: &mut AttemptSlot) -> Result<(Arrival, Reply), Failure> {
        // Replicate has no event stream that carries a complete image.
        let mut in_pieces = slot.attempt.provider_type != ProviderType::Replicate;
        loop {
            // An image model may refuse to stream, and then the request is needed once more.
            let negotiable = in_pieces && slot.attempt.provider_type == ProviderType::OpenaiImage;
            let mut request = if slot.position.final_slot && !negotiable {
                self.request.take()
            } else {
                self.request.clone()
            }
            .expect("only the last attempt takes the request");
            if !in_pieces {
                request.stream = Some(false);
            }
            let prepared =
                self.call
                    .prepare(&mut slot.attempt, request, Some(self.record.as_mut()));
            let prepared = Box::pin(prepared).await?;
            let sent = self
                .call
                .send(slot, &mut self.attempts, prepared, self.record.as_ref());
            let sent = Box::pin(sent).await;
            let refusal = sent.as_ref().err().filter(|failure| {
                negotiable && self.call.commit.is_some() && failure.refuses_stream
            });
            let Some(refusal) = refusal else {
                return sent;
            };
            if !is_attempt_channel_healthy(&self.call.state, &slot.attempt).await {
                return sent;
            }
            self.attempts
                .negotiate(slot, &refusal.error, self.call.mask);
            in_pieces = false;
        }
    }

    /// Notes the failure and lets the next channel try, unless the request ends here.
    async fn fail(&mut self, slot: AttemptSlot, failure: Failure) -> AppResult<()> {
        if failure.is_final {
            self.attempts.last_failed_attempt = Some(slot.attempt);
            return Err(failure.error);
        }
        self.attempts
            .fail(&self.call.state, slot, &failure.error, failure.class)
            .await;
        Ok(())
    }

    fn give_up(self, error: AppError) -> AppError {
        let mut this = self;
        let attempt = this.attempts.last_failed_attempt.take();
        this.end(attempt.as_ref(), &error);
        error
    }

    fn end(self, attempt: Option<&MonoizeAttempt>, error: &AppError) {
        self.record.finish(
            &self.call.auth,
            self.call.log_context(),
            Outcome::Error(attempt, error, self.attempts.tried_providers),
        );
        self.call.note_failure();
    }
}

impl Call {
    fn needs_checkpoint(&self, attempt: &MonoizeAttempt) -> bool {
        self.client == DownstreamProtocol::Responses
            && attempt.provider_type != ProviderType::Responses
            && matches!(
                self.controls.compaction,
                Some(urp::Compact::Now { .. } | urp::Compact::Window)
            )
    }

    fn note_failure(&self) {
        if let Some(capture) = &self.capture {
            capture.note(match self.is_gone() {
                true => Reason::ClientLeft,
                false => Reason::Error,
            });
        }
    }

    async fn new(
        caller: Caller,
        incoming: &mut Incoming,
        sockets: SocketIdentity,
        commit: Option<StreamCommit>,
    ) -> Self {
        let runtime = caller.state.monoize_runtime.read().await.clone();
        let mut controls = controls(&mut incoming.request, caller.client);
        if let Some(turn) = &incoming.history {
            // The gateway keeps this conversation itself, so the upstream does not hear of it. The
            // client reads what it asked for.
            controls.history.previous_id.clone_from(&turn.previous_id);
            controls.history.store = Some(turn.store);
        }
        Self {
            controls,
            logical_model: incoming.request.model.clone(),
            shown_model: incoming.shown_model().to_owned(),
            gemini_v1: incoming.gemini_v1,
            gemini_array: incoming.gemini_array,
            state: caller.state,
            auth: caller.auth,
            client: caller.client,
            request_id: caller.request_id,
            request_ip: caller.request_ip,
            capture: caller.capture,
            started_at: caller.started_at,
            turn: caller.turn,
            gone: caller.gone.subscribe(),
            on_disconnect: runtime.disconnect_mode,
            commit,
            sockets,
            mask: runtime.mask_sensitive_info,
            retried_reasoning: false,
        }
    }

    /// Reads a complete answer, also from an upstream that only streams. The response is absent
    /// when the client left and the reader stopped.
    async fn read_whole(
        &self,
        attempt: &MonoizeAttempt,
        arrival: &mut Arrival,
        reply: Reply,
    ) -> Result<(Option<Response>, Meter), Failure> {
        let (mut reader, held) = match reply {
            Reply::Body(body) => {
                let read = arrival.decode(attempt, body, self.mask).map(|response| {
                    let meter = Meter::of(&response);
                    (Some(response), meter)
                });
                return self.settle_failure(attempt, arrival, read).await;
            }
            Reply::Events(reader) => (reader, Vec::new()),
            Reply::Opened(opened) => (opened.reader, opened.held),
        };
        let read = match reader.collect(held).await {
            _ if reader.meter().is_cut && !reader.has_answer() => Err(errors::client_gone().into()),
            _ if reader.meter().is_cut => Ok((None, reader.into_meter())),
            Ok(Ok(response)) => Ok((Some(response), reader.into_meter())),
            Ok(Err(error)) => Err(errors::reported_failure(
                &error,
                arrival.response,
                self.mask,
            )),
            Err(error) => Err(errors::broken_stream(error, arrival.response)),
        };
        self.settle_failure(attempt, arrival, read).await
    }

    /// Reads a stream up to its first output. A complete answer becomes a stream first.
    async fn open_stream(
        &self,
        attempt: &MonoizeAttempt,
        arrival: &mut Arrival,
        reply: Reply,
        record: &dyn RequestRecord,
    ) -> Result<gate::Opened, Failure> {
        let reader = match reply {
            Reply::Opened(opened) => return Ok(opened),
            Reply::Events(reader) => Ok(reader),
            Reply::Body(body) => arrival
                .decode(attempt, body, self.mask)
                .and_then(|response| {
                    // This answer is complete and has not reached the client yet.
                    record.check_usage(attempt, response.end.usage.as_ref())?;
                    Ok(Box::new(EventReader::replay(response, self.started_at)))
                }),
        };
        let opened = match reader {
            Ok(reader) => {
                // Accepting the request is enough for the status line of HTTP. A socket only
                // accepts with its first event.
                if let Some(commit) = &self.commit
                    && arrival.turn.is_none()
                {
                    commit.accept(self.visible_headers(attempt, arrival));
                }
                let accept = || {
                    if let Some(commit) = &self.commit {
                        commit.accept(Vec::new());
                    }
                };
                gate::open(self, reader, arrival.response, accept, record).await
            }
            Err(failure) => Err(failure),
        };
        self.settle_failure(attempt, arrival, opened).await
    }

    /// Completes a failure with what only the transport knows.
    async fn settle_failure<T>(
        &self,
        attempt: &MonoizeAttempt,
        arrival: &mut Arrival,
        read: Result<T, Failure>,
    ) -> Result<T, Failure> {
        let mut failure = match read {
            Ok(read) => return Ok(read),
            Err(failure) => failure,
        };
        if let Some(turn) = &arrival.turn {
            failure.is_final |= !self.may_move_on(turn, &failure.error);
            // The socket feeder confirms that no output, usage or response ID preceded this
            // create rejection. A later error with the same code is not safe to replay.
            failure.rejects_reasoning = !failure.is_final
                && failure.error.reported.as_deref().is_some_and(|error| {
                    error.status == Some(400)
                        && error.class.as_deref() == Some("invalid_request_error")
                        && error.code.as_deref() == Some("invalid_encrypted_content")
                });
        }
        failure.is_final |= socket::may_run(attempt, &failure.error);
        // Headers in the body of an error frame describe the failure better than those of the
        // response, which was a success up to there.
        for (name, value) in std::mem::take(&mut arrival.headers) {
            let known = &mut failure.error.forwarded_headers;
            if !known.iter().any(|(present, _)| *present == name) {
                known.push((name, value));
            }
        }
        arrival.end_recording(Some(capture::describe(&failure.error)));
        Err(failure)
    }

    /// Only a client of the same protocol understands the headers of the upstream.
    fn visible_headers(
        &self,
        attempt: &MonoizeAttempt,
        arrival: &mut Arrival,
    ) -> crate::error::ForwardedHeaders {
        let headers = std::mem::take(&mut arrival.headers);
        let same = attempt
            .source_protocol(self.client)
            .is_same_family(attempt.provider_type);
        if same { headers } else { Vec::new() }
    }

    /// The format of generated speech. No answer of OpenAI names it.
    fn speech_format(&self) -> Option<&str> {
        self.controls.audio.as_ref()?.format.as_deref()
    }

    fn is_gone(&self) -> bool {
        *self.gone.borrow()
            || self
                .turn
                .as_ref()
                .is_some_and(ResponsesWsTurn::is_disconnected)
    }

    fn log_context(&self) -> RequestLogContext<'_> {
        let reasoning = self.controls.reasoning.as_ref();
        RequestLogContext {
            model: &self.logical_model,
            is_stream: self.commit.is_some(),
            started_at: self.started_at,
            request_id: self.request_id.as_deref(),
            request_ip: self.request_ip.as_deref(),
            reasoning_effort: reasoning
                .and_then(|reasoning| reasoning.effort.as_ref())
                .map(|effort| effort.as_str()),
        }
    }
}

impl SocketIdentity {
    fn of(
        caller: &Caller,
        session: Option<&str>,
        request: &Request,
        attempts: &[MonoizeAttempt],
    ) -> Self {
        let used = attempts.iter().any(|attempt| {
            attempt.provider_type == ProviderType::Responses
                && (attempt.responses.store_continuation || attempt.responses.pooled())
        });
        if !used && caller.turn.is_none() {
            return Self::default();
        }
        Self {
            transport: sockets::transport_identity(&caller.headers, session, request),
            metadata: sockets::metadata_signature(request),
        }
    }
}

/// Everything but the conversation, which can be large and is not repeated in an answer. Only
/// Responses repeats the instructions and the tools.
fn controls(request: &mut Request, client: DownstreamProtocol) -> Request {
    let input = std::mem::take(&mut request.input);
    let repeats = client == DownstreamProtocol::Responses;
    let tools = if repeats {
        Vec::new()
    } else {
        std::mem::take(&mut request.tools)
    };
    let mut controls = request.clone();
    if repeats {
        let count = input.instructions();
        let messages = input.nodes[..count]
            .iter()
            .filter_map(|node| node.msg)
            .max();
        controls.input = Transcript {
            messages: input.messages[..messages.map_or(0, |id| id.0 as usize + 1)].to_vec(),
            nodes: input.nodes[..count].to_vec(),
        };
    } else {
        request.tools = tools;
    }
    request.input = input;
    controls
}

/// Whether an upstream may be asked again later for this response by its id.
fn is_stored(status: &Status) -> bool {
    matches!(status, Status::Completed | Status::Incomplete)
}
