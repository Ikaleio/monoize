//! Pays for an answer and writes it down.

use super::capture::DumpAnswer;
use super::send::Arrival;
use super::*;
use crate::error::ForwardedHeaders;
use crate::request_capture::SseFrameCapture;
use crate::settlement::SettledUsage;
use crate::urp::{ApiError, Kind, Losses, Media, Medium, Node, Source, codec::images};

/// The nodes that can cost more than their tokens. The text of an answer does not have to outlive
/// its delivery for them.
#[derive(Default)]
pub(super) struct Billed(Vec<Node>);

impl Billed {
    pub(super) fn of<'a>(nodes: impl Iterator<Item = &'a Node>) -> Self {
        let costs = |node: &&Node| match &node.kind {
            Kind::BuiltinCall(_) => true,
            Kind::Media(media) => media.generated.is_some() || media.medium == Medium::Image,
            _ => false,
        };
        Self(nodes.filter(costs).map(without_bytes).collect())
    }
}

/// Only the number and the facts of media matter for a price.
fn without_bytes(node: &Node) -> Node {
    let Kind::Media(media) = &node.kind else {
        return node.clone();
    };
    let media = Media {
        medium: media.medium,
        source: Source::Text {
            text: String::new(),
        },
        media_type: None,
        filename: None,
        title: None,
        context: None,
        detail: None,
        purpose: media.purpose,
        generated: media.generated.clone(),
        thought: media.thought,
    };
    Node::new(node.role.clone(), Kind::Media(media.into()))
}

/// A complete answer that the client is about to get.
struct Written {
    meter: Meter,
    billed: Billed,
    tried: Vec<TriedProvider>,
    answered_by: Option<String>,
    dispatch: Option<sockets::UpstreamDispatch>,
}

/// A stream after its last byte.
pub(super) struct Finished {
    pub(super) meter: Meter,
    pub(super) first_frame_ms: Option<u64>,
    pub(super) result: AppResult<()>,
    pub(super) billed: Billed,
    pub(super) rebuilt: Option<Response>,
    pub(super) frames: Option<SseFrameCapture>,
    pub(super) tried: Vec<TriedProvider>,
    pub(super) is_gone: bool,
}

/// Why the answer has no image.
fn missing_image(response: &Response) -> Option<ApiError> {
    match response.end.status {
        Status::Failed | Status::Cancelled => Some(response.end.error.clone().unwrap_or_default()),
        _ => images::openai::missing_image(&response.output),
    }
}

/// Rough, for an answer without usage.
fn estimated_tokens(bytes: u64) -> u64 {
    bytes.div_ceil(4)
}

impl Exchange {
    pub(super) async fn finish_whole(
        mut self,
        slot: AttemptSlot,
        mut arrival: Arrival,
        response: Response,
        meter: Meter,
    ) -> AppResult<(Value, ForwardedHeaders)> {
        let attempt = &slot.attempt;
        let call = &self.call;
        if missing_usage_rejects(&call.auth, attempt, meter.usage.as_ref()) {
            return Err(self.end(attempt, missing_usage_error()).await);
        }
        self.request = None;
        update_pending_channel_info(&call.state, &call.auth, attempt, call.log_context()).await;
        mark_channel_success(&call.state, attempt).await;
        refresh_channel_affinity(&call.state, attempt).await;
        if let Some(turn) = &arrival.turn {
            arrival.continuation.dispatch = turn.dispatch();
        }
        if let Some(dump) = arrival.take_dump() {
            // A native body speaks for itself.
            let rebuilt = dump.received.is_none().then_some(&response);
            let answer = DumpAnswer {
                response: rebuilt,
                ..DumpAnswer::default()
            };
            dump.push(call, attempt, answer).await;
        }
        let stored = arrival.continuation.stored.take();
        if let Some(stored) = stored.filter(|_| is_stored(&response.end.status)) {
            stored.record(&response.head.id, response.output.clone());
        }
        let billed = Billed::of(response.output.nodes.iter());
        let mut history = self.history.take();
        let written = call.write_whole(attempt, &mut arrival, response, history.as_mut());
        let body = match written.await {
            Ok(body) => body,
            Err(error) => return Err(self.end(attempt, error).await),
        };
        let written = Written {
            answered_by: arrival.answered_by(&meter),
            dispatch: arrival.continuation.dispatch,
            tried: std::mem::take(&mut self.attempts.tried_providers),
            meter,
            billed,
        };
        call.settle_whole(attempt, written).await;
        if let Some(history) = history {
            history.commit();
        }
        Ok((body, call.visible_headers(attempt, &mut arrival)))
    }
}

impl Call {
    /// The body for the client.
    async fn write_whole(
        &self,
        attempt: &MonoizeAttempt,
        arrival: &mut Arrival,
        mut response: Response,
        history: Option<&mut responses_history::HistoryContext>,
    ) -> AppResult<Value> {
        if let Some(format) = self.speech_format() {
            crate::media::name_speech(&mut response.output, format);
        }
        if let Some(error) = &mut response.end.error {
            errors::sanitize(error, self.mask);
        }
        let mut response = arrival.shaper.response(response).await?;
        if let Some(history) = history {
            if let Some(scope) = channel_file_scope(attempt, self.client) {
                history.set_channel(scope);
            }
            history.response(&mut response);
        }
        if self.client == DownstreamProtocol::Images
            && let Some(error) = missing_image(&response)
        {
            // An image client only learns from an HTTP error that there is no image.
            return Err(errors::reported_failure(&error, arrival.response, self.mask).error);
        }
        let mut losses = Losses::default();
        let client = self.codec_client(attempt);
        let body = codecs::encode_response(self.client, response, &client, &mut losses);
        if !losses.is_empty() {
            tracing::debug!(
                request_id = self.request_id,
                ?losses,
                "left out of the answer"
            );
        }
        body.map_err(|error| {
            // The request was fine, so this is no fault of the client.
            AppError::new(
                StatusCode::BAD_GATEWAY,
                "unsupported_content",
                error.to_string(),
            )
        })
    }

    /// Settles a complete answer. The upstream did its work, so a failure here only marks the log.
    async fn settle_whole(&self, attempt: &MonoizeAttempt, written: Written) {
        let Written {
            meter,
            billed,
            tried,
            answered_by,
            dispatch,
        } = written;
        let usage = meter.usage.as_ref();
        let settled = SettledUsage::reported(usage);
        match self.charge(attempt, settled, &billed, &meter).await {
            Ok(charge) => {
                let success = RequestLogSuccess {
                    usage,
                    charge,
                    ttfb_ms: None,
                    ttft_ms: None,
                    meter: None,
                    tried_providers: tried,
                    client_gone: self.is_gone(),
                    upstream_response_model: answered_by,
                    upstream_dispatch: dispatch,
                };
                spawn_request_log(
                    &self.state,
                    &self.auth,
                    attempt,
                    self.log_context(),
                    success,
                );
            }
            Err(error) => spawn_request_log_settlement_error(
                &self.state,
                &self.auth,
                attempt,
                self.log_context(),
                &error,
                usage,
                tried,
            ),
        }
        self.capture.persist(usage, false).await;
    }

    async fn charge(
        &self,
        attempt: &MonoizeAttempt,
        usage: SettledUsage<'_>,
        billed: &Billed,
        meter: &Meter,
    ) -> AppResult<ChargeComputation> {
        let request = SettlementRequest {
            usage,
            output: &billed.0,
            answerer: Answerer::from(meter),
        };
        let request_id = self.request_id.as_deref();
        maybe_charge_settled(
            &self.state,
            &self.auth,
            attempt,
            &self.logical_model,
            request,
            request_id,
        )
        .await
    }

    pub(super) async fn settle_stream(
        &self,
        attempt: &MonoizeAttempt,
        arrival: Arrival,
        finished: Finished,
    ) {
        if let Some(error) = finished.meter.failure().cloned() {
            let failure = errors::reported_failure(&error, arrival.response, self.mask);
            let class = failure
                .error
                .reported_error
                .classify(
                    &attempt.failure_classification_rules,
                    arrival.response.status(),
                )
                .or(failure.class);
            let usage = finished.meter.usage.clone();
            self.write_failure(attempt, arrival, finished, class, &error, usage)
                .await;
        } else if let Err(error) = &finished.result {
            tracing::warn!("the stream failed on its way: {}", error.message);
            // A rule or an encoder says nothing about the channel.
            let class =
                is_upstream_adapter_failure(error).then_some(RetryableFailureClass::Transient);
            let error = errors::logged_error(error);
            self.write_failure(attempt, arrival, finished, class, &error, None)
                .await;
        } else {
            self.settle_complete(attempt, arrival, finished).await;
        }
    }

    /// Nobody pays for a stream that failed, whoever failed it.
    async fn write_failure(
        &self,
        attempt: &MonoizeAttempt,
        mut arrival: Arrival,
        finished: Finished,
        class: Option<RetryableFailureClass>,
        error: &ApiError,
        usage: Option<crate::urp::Usage>,
    ) {
        if let Some(class) = class {
            record_midstream_terminal_failure(&self.state, attempt, class).await;
        }
        spawn_request_log_reported_error(
            &self.state,
            &self.auth,
            attempt,
            self.log_context(),
            RequestLogStreamError {
                ttfb_ms: finished.first_frame_ms,
                ttft_ms: finished.meter.first_token_ms,
                error,
                tried_providers: finished.tried,
                usage: usage.as_ref(),
            },
        );
        if let Some(dump) = arrival.take_dump() {
            let answer = DumpAnswer {
                frames: finished.frames.as_ref(),
                response: finished.rebuilt.as_ref(),
                error: Some(json!({
                    "message": error.message,
                    "code": error.code,
                    "status": error.status,
                })),
            };
            dump.push(self, attempt, answer).await;
        }
        self.capture
            .persist(finished.meter.usage.as_ref(), true)
            .await;
    }

    async fn settle_complete(
        &self,
        attempt: &MonoizeAttempt,
        mut arrival: Arrival,
        finished: Finished,
    ) {
        let Finished {
            meter,
            first_frame_ms,
            billed,
            rebuilt,
            frames,
            tried,
            is_gone,
            result: _,
        } = finished;
        let usage = StreamUsage::of(attempt, meter.usage.clone(), || {
            (
                estimated_tokens(arrival.sent_bytes as u64),
                estimated_tokens(meter.text_bytes),
            )
        });
        let settled = usage.settled();
        let charge = self.charge(attempt, usage.settled(), &billed, &meter).await;
        let charge = match charge {
            Ok(charge) => charge,
            Err(error) => {
                tracing::error!(code = %error.code, "failed to settle a stream: {}", error.message);
                let error = RequestLogStreamError {
                    ttfb_ms: first_frame_ms,
                    ttft_ms: meter.first_token_ms,
                    error: &billing_settlement_error(&error),
                    tried_providers: tried,
                    usage: settled.usage(),
                };
                let context = self.log_context();
                spawn_request_log_reported_error(&self.state, &self.auth, attempt, context, error);
                self.capture.persist(settled.usage(), true).await;
                return;
            }
        };
        refresh_channel_affinity(&self.state, attempt).await;
        spawn_request_log(
            &self.state,
            &self.auth,
            attempt,
            self.log_context(),
            RequestLogSuccess {
                usage: settled.usage(),
                charge,
                ttfb_ms: first_frame_ms,
                ttft_ms: meter.first_token_ms,
                meter: Some(&meter),
                tried_providers: tried,
                client_gone: is_gone,
                upstream_response_model: arrival.answered_by(&meter),
                upstream_dispatch: arrival.continuation.dispatch,
            },
        );
        if let Some(dump) = arrival.take_dump() {
            let answer = DumpAnswer {
                frames: frames.as_ref(),
                response: rebuilt.as_ref(),
                error: None,
            };
            dump.push(self, attempt, answer).await;
        }
        self.capture.persist(meter.usage.as_ref(), false).await;
    }
}

impl Arrival {
    /// The model that answered, when it is not the one that the gateway asked for.
    fn answered_by(&self, meter: &Meter) -> Option<String> {
        mismatched_upstream_response_model(&self.model, meter.model.as_deref()?)
    }
}
