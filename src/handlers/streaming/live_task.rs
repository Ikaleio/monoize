use super::*;
use crate::urp::stream_encode::StreamEncoderDriver;

impl StreamForward {
    /// Runs a committed live stream directly on the current forwarding task,
    /// fusing replay, output retention, foreign-protocol filtering, stream
    /// transforms, optional capture reconstruction, Responses history
    /// decoration, and downstream encoding into a single pipeline loop without
    /// intermediate tasks or channels.
    pub(super) async fn run_live(
        self,
        attempt: MonoizeAttempt,
        plan: AttemptPlan,
        stream: LiveStream,
        tx: mpsc::Sender<Event>,
    ) {
        // Explicitly destructure and drop `original_req` and remaining candidate
        // attempts BEFORE entering the live streaming loop so zero setup state
        // stays alive across the stream lifetime.
        let Self {
            request,
            original_req,
            history_context,
            pending_request_log_guard,
            attempts,
        } = self;
        drop(original_req);
        let tried_providers = attempts.tried_providers;
        let capture_frames = request
            .capture
            .session
            .as_ref()
            .map(|_| crate::request_capture::SseFrameCapture::new());
        let capture_reconstructed = request.capture.session.is_some();
        let history = history_context
            .map(|history| history.with_resource_scope(media_resource_scope(&attempt)));
        let LiveStream {
            committed,
            runtime_metrics,
            namespace_aliases,
            responses_echo,
            estimated_input_tokens,
            mask_sensitive_info,
            is_local_warmup,
            capture,
            continuation,
        } = stream;
        let reasoning_envelope = request.auth.reasoning_envelope_enabled.then(|| {
            (
                reasoning_envelope_provider_type(attempt.provider_type).to_string(),
                capture.upstream_model.clone(),
            )
        });
        let pipeline = StreamTransformPipeline::new(
            &request.state,
            &attempt,
            &request.auth,
            &request.transform_match_model,
            plan.transforms,
            reasoning_envelope,
        );
        let transform_pipeline = pipeline.has_work().then_some(pipeline);
        let stages = LiveStages {
            committed,
            transform_pipeline,
            namespace_aliases,
            foreign_target: foreign_response_target(request.downstream, attempt.provider_type),
            downstream: request.downstream,
            request_id: request.request_id.clone(),
            mask_sensitive_info,
            capture_reconstructed,
            history,
            stored: continuation.stored,
            encode_options: StreamEncodeOptions {
                logical_model: request.downstream_model().to_owned(),
                wire: plan.wire,
                mask_sensitive_info,
                chat_include_usage: request.chat_include_usage,
                responses_request_echo: responses_echo,
                responses_codex: attempt.provider_type == ProviderType::Responses
                    && attempt.responses.dialect == crate::monoize_routing::ResponsesDialect::Codex,
            },
        };
        let forwarding = LiveForwarding {
            request,
            attempt: Box::new(attempt),
            tried_providers,
            pending_request_log_guard,
            stages,
            runtime_metrics,
            estimated_input_tokens,
            mask_sensitive_info,
            is_local_warmup,
            capture,
            capture_frames,
            upstream_dispatch: continuation.dispatch,
        };
        Box::pin(forwarding.run(tx)).await;
    }
}

/// The stage inputs of a live stream: decode → retain → transform →
/// (capture tap) → (history) → encode.
struct LiveStages {
    committed: CommittedUpstreamStream,
    transform_pipeline: Option<StreamTransformPipeline>,
    namespace_aliases: HashMap<String, urp::ToolIdentity>,
    foreign_target: Option<urp::ProviderProtocol>,
    downstream: DownstreamProtocol,
    request_id: Option<String>,
    mask_sensitive_info: bool,
    capture_reconstructed: bool,
    history: Option<responses_history::HistoryContext>,
    /// Indexed with the output before response transforms.
    stored: Option<crate::upstream_websocket::StoredTurn>,
    encode_options: StreamEncodeOptions,
}

struct LiveStageOutcome {
    result: AppResult<()>,
    settled_output: Vec<urp::Node>,
    reconstructed: Option<Value>,
    history_commit: Option<(responses_history::HistoryContext, urp::UrpResponse)>,
}

struct LiveStageSink {
    encoder: StreamEncoderDriver,
    capture_reconstructed: bool,
    history: Option<responses_history::HistoryContext>,
    reconstructed: Option<Value>,
    history_response: Option<urp::UrpResponse>,
    encode_result: AppResult<()>,
}

impl LiveStageSink {
    async fn emit(&mut self, mut ev: urp::UrpStreamEvent) -> bool {
        if self.capture_reconstructed
            && let Some(rec) = reconstructed_from_response_done(&ev)
        {
            self.reconstructed = Some(rec);
        }
        if let Some(history) = &self.history
            && let Some(resp) = history.decorate_stream_event(&mut ev)
        {
            self.history_response = Some(resp);
        }
        if self.encode_result.is_ok()
            && let Err(err) = self.encoder.feed(ev).await
        {
            self.encode_result = Err(err);
            return false;
        }
        true
    }

    async fn emit_batch(&mut self, batch: StreamEventBatch) -> bool {
        match batch {
            StreamEventBatch::One(ev) => self.emit(*ev).await,
            StreamEventBatch::Many(evs) => {
                for ev in evs {
                    if !self.emit(ev).await {
                        return false;
                    }
                }
                true
            }
        }
    }
}

async fn next_live_event(
    buffered: &mut Option<std::vec::IntoIter<urp::UrpStreamEvent>>,
    stream: &mut UpstreamEventStream,
    decode_result: &mut AppResult<()>,
) -> Option<urp::UrpStreamEvent> {
    if let Some(iter) = buffered {
        if let Some(event) = iter.next() {
            return Some(event);
        }
        *buffered = None;
    }
    match stream.next().await {
        Ok(event) => event,
        Err(err) => {
            *decode_result = Err(err);
            None
        }
    }
}

impl LiveStages {
    async fn run(self, tx: mpsc::Sender<Event>) -> LiveStageOutcome {
        let Self {
            committed,
            mut transform_pipeline,
            namespace_aliases,
            foreign_target,
            downstream,
            request_id,
            mask_sensitive_info,
            capture_reconstructed,
            history,
            stored,
            encode_options,
        } = self;

        let CommittedUpstreamStream {
            buffered,
            mut stream,
        } = committed;

        let mut settled_output = Vec::new();
        let (mut response_id, mut settled_status) = (String::new(), None);
        let mut foreign_filter = foreign_target.map(urp::ForeignStreamFilter::new);

        // Single fused pipeline loop for ALL protocols (including Responses with
        // HistoryContext): zero extra tasks, zero intermediate channels, zero
        // per-event Box allocations.
        let mut sink = LiveStageSink {
            encoder: StreamEncoderDriver::new(downstream, tx, encode_options),
            capture_reconstructed,
            history,
            reconstructed: None,
            history_response: None,
            encode_result: Ok(()),
        };
        let mut decode_result: AppResult<()> = Ok(());
        let mut transform_result: AppResult<()> = Ok(());
        let mut buffered_iter = Some(buffered.into_iter());
        while let Some(mut event) =
            next_live_event(&mut buffered_iter, &mut stream, &mut decode_result).await
        {
            if !namespace_aliases.is_empty() {
                restore_tool_namespace_event(&mut event, &namespace_aliases);
            }
            if let Some(filter) = &mut foreign_filter
                && !filter.retain(&mut event)
            {
                continue;
            }
            if matches!(&event, urp::UrpStreamEvent::Error { .. }) {
                normalize_stream_error_event(
                    &mut event,
                    downstream,
                    request_id.as_deref(),
                    mask_sensitive_info,
                );
            }
            match &event {
                urp::UrpStreamEvent::ResponseStart { id, .. } => response_id.clone_from(id),
                urp::UrpStreamEvent::ResponseDone {
                    output, outcome, ..
                } => {
                    settled_output = output.iter().map(|entry| entry.node.clone()).collect();
                    settled_status = outcome.as_ref().map(|outcome| outcome.status);
                }
                _ => {}
            }
            let batch = match transform_pipeline.as_mut() {
                None => StreamEventBatch::One(Box::new(event)),
                Some(pipeline) => match Box::pin(pipeline.process(event)).await {
                    Ok(batch) => batch,
                    Err(err) => {
                        transform_result = Err(err);
                        break;
                    }
                },
            };
            if !sink.emit_batch(batch).await {
                break;
            }
        }
        // Flush and close the upstream stream before finalizing the encoder so
        // early exit on transform/encode error immediately releases upstream.
        let shutdown_result = Box::pin(stream.shutdown()).await;
        if decode_result.is_ok() {
            decode_result = shutdown_result;
        }
        // A decode failure is an interrupted upstream: finalizing the encoder would close the
        // partially streamed items with `.done` frames and claim a completion it never saw.
        if decode_result.is_ok() && transform_result.is_ok() && sink.encode_result.is_ok() {
            sink.encode_result = Box::pin(sink.encoder.end()).await;
        }
        let result = combine_stream_stage_results([
            decode_result,
            Ok(()),
            transform_result,
            sink.encode_result,
        ]);
        if result.is_ok() {
            let output = &settled_output;
            record_stored_response(stored, downstream, &response_id, settled_status, output);
        }
        let history_commit = match (&result, sink.history, sink.history_response) {
            (Ok(()), Some(history), Some(response)) => Some((history, response)),
            _ => None,
        };
        LiveStageOutcome {
            result,
            settled_output,
            reconstructed: sink.reconstructed,
            history_commit,
        }
    }
}

/// The forwarding task of a live attempt.
struct LiveForwarding {
    request: StreamRequest,
    attempt: Box<MonoizeAttempt>,
    tried_providers: Vec<TriedProvider>,
    pending_request_log_guard: Option<PendingRequestLogGuard>,
    stages: LiveStages,
    runtime_metrics: Arc<Mutex<StreamRuntimeMetrics>>,
    estimated_input_tokens: u64,
    mask_sensitive_info: bool,
    is_local_warmup: bool,
    capture: LiveCapture,
    capture_frames: Option<crate::request_capture::SseFrameCapture>,
    upstream_dispatch: Option<crate::upstream_websocket::UpstreamDispatch>,
}

impl LiveForwarding {
    async fn run(self, tx: mpsc::Sender<Event>) {
        let Self {
            request,
            attempt,
            tried_providers,
            pending_request_log_guard,
            stages,
            runtime_metrics,
            estimated_input_tokens,
            mask_sensitive_info,
            is_local_warmup,
            capture,
            capture_frames,
            upstream_dispatch,
        } = self;
        let tx_err = tx.clone();
        let pipeline = Box::pin(stages.run(tx));
        let LiveStageOutcome {
            result: stream_result,
            settled_output,
            reconstructed,
            history_commit,
        } = match capture_frames.clone() {
            Some(frames) => {
                Box::pin(crate::request_capture::with_sse_capture(frames, pipeline)).await
            }
            None => pipeline.await,
        };
        if is_local_warmup {
            // WS6: local warmup fallback never reached an upstream; revoke
            // admission cleanly and never charge or write a request log.
            if let Some(guard) = pending_request_log_guard {
                guard.cancel();
            }
            drop(tx_err);
            return;
        }
        let _pending_request_log_guard = pending_request_log_guard;
        let terminal_visible_output_bytes = decoded_visible_output_bytes(&settled_output);
        let metrics = SettledStreamMetrics::read(
            &runtime_metrics,
            &attempt,
            estimated_input_tokens,
            terminal_visible_output_bytes,
        )
        .await;
        // SE2: a stage failure without an upstream terminal error ends the
        // wire with a Monoize error frame. An upstream transport that broke off
        // instead breaks off the downstream transport at EOF time below.
        let interrupted = metrics.terminal.terminal_error.is_none()
            && stream_result.as_ref().is_err_and(is_upstream_interruption);
        if metrics.terminal.terminal_error.is_none()
            && !interrupted
            && let Err(err) = &stream_result
        {
            Box::pin(emit_stream_error_if_needed(
                request.downstream,
                err,
                request.request_id.as_deref(),
                mask_sensitive_info,
                &tx_err,
                capture_frames.as_ref(),
            ))
            .await;
        }
        // Retained before EOF so a client chaining `previous_response_id`
        // right after EOF finds it.
        if let Some((history, response)) = history_commit {
            Box::pin(history.retain_response(&response)).await;
        }
        // Hold settlement barrier before closing downstream EOF so Turn N+1
        // observes this turn's charge commit.
        let _settling = request.state.db.as_ref().map(|db| {
            db.user_store.begin_stream_settlement(
                request.auth.user_id.as_deref(),
                request.request_id.as_deref(),
            )
        });
        // FP6j-1: dropping the last sender ends the downstream SSE before
        // settlement, logging, and capture persistence.
        let downstream_closed = request.downstream_closed(&tx_err);
        if interrupted && !downstream_closed {
            let _ = tx_err.send(Event::Abort).await;
        }
        drop(tx_err);
        let finish = LiveFinish {
            request,
            attempt: *attempt,
            tried_providers,
            capture,
            capture_frames,
            reconstructed,
            metrics,
            upstream_dispatch,
        };
        Box::pin(finish.finish(stream_result, &settled_output, downstream_closed)).await;
    }
}
