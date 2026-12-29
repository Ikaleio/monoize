//! Deliver terminal outcomes to the host without coupling settlement to the response lifetime.

use super::send::Arrival;
use super::*;
use crate::capture::Reason;
use crate::error::ForwardedHeaders;
use crate::urp::{ApiError, Losses, codec::images};

/// A complete answer that the client is about to get.
struct Written {
    meter: Meter,
    tried: Vec<TriedProvider>,
    answered_by: Option<String>,
    dispatch: Option<sockets::UpstreamDispatch>,
}

/// A stream after its last byte.
pub(super) struct Finished {
    pub(super) meter: Meter,
    pub(super) first_frame_ms: Option<u64>,
    pub(super) result: AppResult<()>,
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
        if let Err(error) = self.record.check_usage(attempt, meter.usage.as_ref()) {
            self.end(Some(attempt), &error);
            return Err(error);
        }
        self.request = None;
        let usage = meter.usage.as_ref();
        self.record
            .channel(&call.auth, call.log_context(), attempt, usage);
        if let Some(turn) = &arrival.turn {
            arrival.continuation.dispatch = turn.dispatch();
        }
        let stored = arrival
            .continuation
            .stored
            .take()
            .filter(|_| is_stored(&response.end.status))
            .map(|stored| (stored, response.head.id.clone(), response.output.clone()));
        let mut history = self.history.take();
        let written = call.write_whole(attempt, &mut arrival, response, history.as_mut());
        let body = match written.await {
            Ok(body) => body,
            Err(error) => {
                arrival.end_recording(Some(capture::describe(&error)));
                self.end(Some(attempt), &error);
                return Err(error);
            }
        };
        arrival.end_recording(None);
        mark_channel_success(&call.state, attempt).await;
        refresh_channel_affinity(&call.state, attempt).await;
        if let Some((stored, id, output)) = stored {
            stored.record(&id, output);
        }
        let written = Written {
            answered_by: arrival.answered_by(&meter),
            dispatch: arrival.continuation.dispatch,
            tried: std::mem::take(&mut self.attempts.tried_providers),
            meter,
        };
        call.settle_whole(attempt, written, self.record).await;
        if let Some(history) = history {
            history.commit();
        }
        Ok((body, call.visible_headers(attempt, &mut arrival)))
    }
}

impl Exchange {
    /// Settles an answer that the reader stopped before it was complete.
    pub(super) async fn settle_cut(mut self, slot: AttemptSlot, arrival: Arrival, meter: Meter) {
        let finished = Finished {
            meter,
            first_frame_ms: None,
            result: Ok(()),
            tried: std::mem::take(&mut self.attempts.tried_providers),
            is_gone: true,
        };
        let settled = self
            .call
            .settle_stream(&slot.attempt, arrival, finished, self.record);
        Box::pin(settled).await;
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
        let mut history = history;
        if let Some(history) = &mut history
            && let Some(scope) = channel_file_scope(attempt, self.client)
        {
            history.set_channel(scope);
        }
        let response = if self.needs_checkpoint(attempt) {
            arrival
                .shaper
                .checkpoint(response, history, &attempt.upstream_model)
                .await?
        } else {
            let mut response = arrival.shaper.response(response).await?;
            if let Some(history) = history {
                history.response(&mut response);
            }
            response
        };
        if self.client == DownstreamProtocol::AnthropicMessages
            && !self.client.is_same_family(attempt.provider_type)
            && let Some(error) = urp::codec::messages::failure(&response.end)
        {
            return Err(errors::reported_failure(&error, arrival.response, self.mask).error);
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
    async fn settle_whole(
        &self,
        attempt: &MonoizeAttempt,
        written: Written,
        mut record: Box<dyn RequestRecord>,
    ) {
        let Written {
            meter,
            tried,
            answered_by,
            dispatch,
        } = written;
        let usage = meter.usage.as_ref();
        record
            .settle(&self.auth, attempt, Answer::Whole(&meter))
            .await;
        let success = RequestLogSuccess {
            usage,
            ttfb_ms: None,
            ttft_ms: None,
            meter: None,
            tried_providers: tried,
            client_gone: self.is_gone(),
            upstream_response_model: answered_by,
            upstream_dispatch: dispatch,
        };
        record.finish(
            &self.auth,
            self.log_context(),
            Outcome::Success(attempt, success),
        );
        if let Some(capture) = &self.capture {
            capture.note_usage(usage);
        }
    }

    pub(super) async fn settle_stream(
        &self,
        attempt: &MonoizeAttempt,
        arrival: Arrival,
        finished: Finished,
        record: Box<dyn RequestRecord>,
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
            self.write_failure(attempt, arrival, finished, class, &error, record)
                .await;
        } else if let Err(error) = &finished.result {
            tracing::warn!("the stream failed on its way: {}", error.message);
            // A rule or an encoder says nothing about the channel.
            let class =
                is_upstream_adapter_failure(error).then_some(RetryableFailureClass::Transient);
            let error = errors::logged_error(error);
            self.write_failure(attempt, arrival, finished, class, &error, record)
                .await;
        } else {
            self.settle_complete(attempt, arrival, finished, record)
                .await;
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
        record: Box<dyn RequestRecord>,
    ) {
        if let Some(class) = class {
            record_midstream_terminal_failure(&self.state, attempt, class).await;
        }
        let report = RequestLogStreamError {
            ttfb_ms: finished.first_frame_ms,
            ttft_ms: finished.meter.first_token_ms,
            error,
            tried_providers: finished.tried,
            usage: finished.meter.failure().and(finished.meter.usage.as_ref()),
        };
        record.finish(
            &self.auth,
            self.log_context(),
            Outcome::StreamError(attempt, report),
        );
        arrival.end_recording(Some(json!({
            "message": error.message,
            "code": error.code,
            "status": error.status,
        })));
        self.note_failure();
    }

    async fn settle_complete(
        &self,
        attempt: &MonoizeAttempt,
        mut arrival: Arrival,
        finished: Finished,
        mut record: Box<dyn RequestRecord>,
    ) {
        let Finished {
            meter,
            first_frame_ms,
            tried,
            is_gone,
            result: _,
        } = finished;
        arrival.end_recording(None);
        if let Some(capture) = &self.capture {
            capture.note_usage(meter.usage.as_ref());
            if is_gone {
                capture.note(Reason::ClientLeft);
            }
        }
        let settlement = record
            .settle(
                &self.auth,
                attempt,
                Answer::Stream(&meter, arrival.sent_bytes),
            )
            .await;
        if settlement == SettlementStatus::Settled {
            refresh_channel_affinity(&self.state, attempt).await;
        }
        let success = RequestLogSuccess {
            usage: meter.usage.as_ref(),
            ttfb_ms: first_frame_ms,
            ttft_ms: meter.first_token_ms,
            meter: Some(&meter),
            tried_providers: tried,
            client_gone: is_gone,
            upstream_response_model: arrival.answered_by(&meter),
            upstream_dispatch: arrival.continuation.dispatch,
        };
        record.finish(
            &self.auth,
            self.log_context(),
            Outcome::Success(attempt, success),
        );
        if settlement == SettlementStatus::Failed
            && let Some(capture) = &self.capture
        {
            capture.note(Reason::Error);
        }
    }
}

impl Arrival {
    /// The model that answered, when it is not the one that the gateway asked for.
    fn answered_by(&self, meter: &Meter) -> Option<String> {
        mismatched_upstream_response_model(&self.model, meter.model.as_deref()?)
    }
}
