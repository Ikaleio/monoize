//! Carries a stream from the upstream to the client, one native frame at a time.

use super::frames::{send_named_sse_json, send_plain_sse_data, send_plain_sse_json};
use super::gate::Opened;
use super::send::Arrival;
use super::settle::Finished;
use super::shaping::Shaper;
use super::*;
use crate::monoize_routing::ResponsesDialect;
use crate::urp::{
    ApiError, EventKind, StreamEvent,
    codec::{Client, EncodeStream, WireFrame},
    compat::frame_limit::FrameLimit,
};

impl Exchange {
    pub(super) async fn deliver(
        self,
        attempt: MonoizeAttempt,
        mut arrival: Arrival,
        opened: Opened,
        tx: mpsc::Sender<Event>,
    ) {
        let Self {
            call,
            request,
            history,
            mut record,
            attempts,
        } = self;
        // The stream can last for an hour, and the conversation can be large.
        drop(request);
        let tried = attempts.tried_providers;
        let checkpoint = call.needs_checkpoint(&attempt);
        if !arrival.is_local {
            let has_answered = !opened.reader.meter().is_cut;
            call.note_answer(&attempt, &mut arrival, &opened.reader, record.as_ref());
            if has_answered && !checkpoint {
                mark_channel_success(&call.state, &attempt).await;
            }
        }
        let is_local = arrival.is_local;
        let Opened { held, mut reader } = opened;
        let mut delivery = call.delivery(&attempt, &mut arrival, history, &tx, record.as_ref());
        let result = if checkpoint {
            Box::pin(delivery.checkpoint(held, &mut reader, &attempt.upstream_model)).await
        } else {
            Box::pin(delivery.run(held, &mut reader)).await
        };
        let first_frame_ms = reader.first_frame_ms();
        // Lets go of the upstream before anything else happens.
        let meter = reader.into_meter();
        if is_local {
            record.cancel();
            return;
        }
        if checkpoint && result.is_ok() && meter.failure().is_none() && !meter.is_cut {
            mark_channel_success(&call.state, &attempt).await;
        }
        let is_interrupted =
            meter.ending.is_none() && result.as_ref().is_err_and(errors::is_interruption);
        if let Err(error) = &result
            && !is_interrupted
            && meter.failure().is_none()
        {
            delivery.tell(errors::own_error(error, call.mask)).await;
        }
        delivery.close(result.is_ok() && !meter.is_cut);
        // The next request of this client can arrive right after the end of the body, and has to
        // find the charge of this one.
        record.before_eof(&call.auth);
        let is_gone = call.is_gone() || tx.is_closed();
        if is_interrupted && !is_gone {
            let _ = tx.send(Event::Abort).await;
        }
        drop(tx);
        let finished = Finished {
            meter,
            first_frame_ms,
            result,
            tried,
            is_gone,
        };
        Box::pin(call.settle_stream(&attempt, arrival, finished, record)).await;
    }
}

impl Call {
    /// The list of running requests shows who answers.
    fn note_answer(
        &self,
        attempt: &MonoizeAttempt,
        arrival: &mut Arrival,
        reader: &EventReader,
        record: &dyn RequestRecord,
    ) {
        if let Some(turn) = &self.turn
            && let Some(timing) = &turn.state.timing
        {
            timing.record(self.started_at, reader.first_frame_ms());
        }
        if let Some(turn) = &arrival.turn {
            // A socket only repeats the whole input before the first output.
            arrival.continuation.dispatch = turn.dispatch();
        }
        let usage = reader.meter().usage.as_ref();
        record.channel(&self.auth, self.log_context(), attempt, usage);
    }

    fn delivery<'a>(
        &'a self,
        attempt: &MonoizeAttempt,
        arrival: &'a mut Arrival,
        mut history: Option<responses_history::HistoryContext>,
        tx: &'a mpsc::Sender<Event>,
        record: &'a dyn RequestRecord,
    ) -> Delivery<'a> {
        if let Some(history) = &mut history
            && let Some(scope) = channel_file_scope(attempt, self.client)
        {
            history.set_channel(scope);
        }
        let encoder = codecs::stream_encoder(self.client, &self.codec_client(attempt));
        // A message on a socket is no line of SSE, and the history of the socket needs whole items.
        let limit = self.client.wire().filter(|_| self.turn.is_none());
        let limit = limit.and_then(|client| {
            let limit = self.client_options(attempt).sse_max_frame_length?;
            Some(FrameLimit::new(client, limit))
        });
        Delivery {
            call: self,
            record,
            stored: arrival.continuation.stored.take(),
            shaper: &mut arrival.shaper,
            history,
            encoder,
            limit,
            is_codex: attempt.provider_type == ProviderType::Responses
                && attempt.responses.dialect == ResponsesDialect::Codex,
            tx,
            answer: Answer::default(),
            shown: Shown::default(),
        }
    }

    pub(super) fn codec_client(&self, attempt: &MonoizeAttempt) -> Client<'_> {
        let wire = self.client_options(attempt);
        Client {
            envelopes: self.auth.reasoning_envelope_enabled,
            on_socket: self.turn.is_some(),
            reasoning_content: wire.reasoning_copy(),
            responses_search_links: wire.responses_search_links,
            ..Client::new(&self.controls, &self.shown_model)
        }
    }
}

/// What the provider wrote, before any rule changed it. A stored continuation goes on from it.
#[derive(Default)]
struct Answer {
    id: String,
    status: Option<Status>,
    /// Only for a stored continuation.
    output: Transcript,
}

/// Which report of the upstream the list of running requests shows, and since when.
#[derive(Default)]
pub(super) struct Shown {
    reports: u32,
    at: Option<Instant>,
}

impl Shown {
    /// Some upstreams report with every frame, and each update goes to every open request log.
    const EVERY: Duration = Duration::from_millis(500);

    pub(super) fn update(&mut self, record: &dyn RequestRecord, reader: &EventReader) {
        let meter = reader.meter();
        if meter.reports == self.reports || self.at.is_some_and(|at| at.elapsed() < Self::EVERY) {
            return;
        }
        self.reports = meter.reports;
        self.at = Some(Instant::now());
        record.live(meter, reader.first_frame_ms());
    }
}

struct Delivery<'a> {
    record: &'a dyn RequestRecord,
    call: &'a Call,
    shaper: &'a mut Shaper,
    history: Option<responses_history::HistoryContext>,
    encoder: Box<dyn EncodeStream + Send>,
    limit: Option<FrameLimit>,
    /// A Codex channel answers, whose frames say their type in the JSON alone.
    is_codex: bool,
    tx: &'a mpsc::Sender<Event>,
    /// The next request may continue from this answer.
    stored: Option<sockets::StoredTurn>,
    answer: Answer,
    shown: Shown,
}

impl Delivery<'_> {
    async fn checkpoint(
        &mut self,
        held: Vec<Vec<StreamEvent>>,
        reader: &mut EventReader,
        model: &str,
    ) -> AppResult<()> {
        // A relay can itself have picked a native Responses upstream. Keep its original frames.
        let native = held.iter().flatten().any(|event| {
            let layout = event.frame.as_ref().and_then(|frame| frame.native.as_ref());
            layout.is_some_and(|layout| layout.origin() == urp::Protocol::Responses)
        });
        if native {
            return self.run(held, reader).await;
        }
        let response = match reader.collect(held).await? {
            _ if reader.meter().is_cut => return Ok(()),
            Ok(response) => response,
            Err(mut error) => {
                errors::sanitize(&mut error, self.call.mask);
                self.tell(*error).await;
                return Ok(());
            }
        };
        let response = self
            .shaper
            .checkpoint(response, self.history.as_mut(), model)
            .await?;
        if self.stored.is_some() {
            self.answer = Answer {
                id: response.head.id.clone(),
                status: Some(response.end.status.clone()),
                output: response.output.clone(),
            };
        }
        for events in urp::codec::stream::replay(response) {
            for frame in self.encoder.push(events) {
                self.send(frame).await?;
            }
        }
        Ok(())
    }

    async fn run(
        &mut self,
        held: Vec<Vec<StreamEvent>>,
        reader: &mut EventReader,
    ) -> AppResult<()> {
        self.shown.update(self.record, reader);
        for events in held {
            self.pass(events).await?;
        }
        if let Some(history) = &mut self.history {
            history.store_input();
        }
        while let Some(events) = reader.next().await? {
            self.shown.update(self.record, reader);
            self.pass(events).await?;
        }
        send_end(self.call.client, self.tx).await
    }

    /// Takes the events of one native frame to the client. One that left is no reason to stop here:
    /// the reader knows how long the upstream is still needed.
    async fn pass(&mut self, mut events: Vec<StreamEvent>) -> AppResult<()> {
        if let Some(format) = self.call.speech_format() {
            crate::media::name_speech(events.as_mut_slice(), format);
        }
        for event in &mut events {
            self.observe(event);
        }
        let mut events = self.shaper.events(events).await?;
        if let Some(history) = &mut self.history {
            history.events(&mut events);
        }
        for mut frame in self.encoder.push(events) {
            if self.is_codex {
                frame.name = None;
            }
            self.send(frame).await?;
        }
        Ok(())
    }

    async fn send(&mut self, frame: WireFrame) -> AppResult<()> {
        let Some(limit) = &mut self.limit else {
            return send_frame(self.tx, frame).await;
        };
        for frame in limit.apply(frame) {
            send_frame(self.tx, frame).await?;
        }
        Ok(())
    }

    fn observe(&mut self, event: &mut StreamEvent) {
        match &mut event.kind {
            EventKind::Start { head } | EventKind::Progress { head } if !head.id.is_empty() => {
                self.answer.id.clone_from(&head.id);
            }
            EventKind::Done {
                messages,
                output,
                end,
            } => {
                let nodes = output.iter().map(|entry| &entry.node);
                if self.stored.is_some() {
                    self.answer.output = Transcript::new(messages.iter().cloned(), nodes.cloned());
                }
                self.answer.status = Some(end.status.clone());
                if let Some(error) = &mut end.error {
                    errors::sanitize(error, self.call.mask);
                }
            }
            EventKind::Error { error } => errors::sanitize(error, self.call.mask),
            _ => {}
        }
    }

    /// Ends the stream with an error of the gateway, in the state that the client is in.
    async fn tell(&mut self, error: ApiError) {
        let error = StreamEvent::new(EventKind::Error {
            error: Box::new(error),
        });
        for frame in self.encoder.push(vec![error]) {
            let _ = self.send(frame).await;
        }
        let _ = send_end(self.call.client, self.tx).await;
    }

    /// Keeps the answer for later requests, but only a complete one.
    fn close(self, is_complete: bool) {
        let Answer { id, status, output } = self.answer;
        if is_complete {
            if let Some(stored) = self.stored
                && status.as_ref().is_some_and(is_stored)
            {
                stored.record(&id, output);
            }
            if let Some(history) = self.history {
                history.commit();
            }
        }
    }
}

async fn send_frame(tx: &mpsc::Sender<Event>, frame: WireFrame) -> AppResult<()> {
    match frame.name {
        Some(name) => send_named_sse_json(tx, &name, frame.data).await,
        None => send_plain_sse_json(tx, &frame.data).await,
    }
}

/// Only Chat marks the end of a stream, also after an error.
async fn send_end(client: DownstreamProtocol, tx: &mpsc::Sender<Event>) -> AppResult<()> {
    match client {
        DownstreamProtocol::ChatCompletions => send_plain_sse_data(tx, "[DONE]").await,
        _ => Ok(()),
    }
}

/// The whole stream of a request that failed after its status line went out.
pub(super) async fn send_error(
    client: DownstreamProtocol,
    request_id: Option<&str>,
    error: ApiError,
    tx: &mpsc::Sender<Event>,
) {
    let nothing = Request::default();
    let mut encoder = codecs::stream_encoder(
        client,
        &Client {
            request_id,
            ..Client::new(&nothing, "")
        },
    );
    let error = StreamEvent::new(EventKind::Error {
        error: Box::new(error),
    });
    for frame in encoder.push(vec![error]) {
        let _ = send_frame(tx, frame).await;
    }
    let _ = send_end(client, tx).await;
}
