use super::*;
use crate::transforms::{TransformPlan, TransformRuntimeContext, TransformTarget};

pub(in crate::handlers) fn resolve_transform_plan(
    state: &AppState,
    attempt: &MonoizeAttempt,
    global_rules: &[TransformRuleConfig],
    auth: &crate::auth::AuthResult,
    model: &str,
) -> AppResult<TransformPlan> {
    resolve_rules(
        state,
        [
            attempt.provider_transforms(),
            global_rules,
            &auth.transforms,
        ],
        model,
        TransformTarget {
            provider_type: attempt.provider_type,
            supports_explicit_cache_breakpoints: attempt.supports_explicit_cache_breakpoints(),
        },
        None,
    )
}

pub(in crate::handlers) fn resolve_probe_transform_plan(
    state: &AppState,
    provider_rules: &[TransformRuleConfig],
    global_rules: &[TransformRuleConfig],
    model: &str,
    provider_type: ProviderType,
    supports_explicit_cache_breakpoints: bool,
) -> AppResult<TransformPlan> {
    resolve_rules(
        state,
        [provider_rules, global_rules, &[]],
        model,
        TransformTarget {
            provider_type,
            supports_explicit_cache_breakpoints,
        },
        Some(Phase::Request),
    )
}

fn resolve_rules(
    state: &AppState,
    rules: [&[TransformRuleConfig]; 3],
    model: &str,
    target: TransformTarget,
    only_phase: Option<Phase>,
) -> AppResult<TransformPlan> {
    let registry = state.transform_registry.as_ref();
    let custom = rules
        .iter()
        .any(|scope| !scope.is_empty())
        .then(|| state.transform_snapshot());
    let resolver = match custom.as_deref() {
        Some(snapshot) => transforms::TransformResolver::new(registry, snapshot),
        None => transforms::TransformResolver::from(registry),
    };
    resolver
        .plan(rules, model, target, only_phase)
        .map_err(|error| {
            AppError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "transform_init_failed",
                error.to_string(),
            )
        })
}

fn transform_context(
    state: &AppState,
    target: TransformTarget,
    phase: Phase,
) -> TransformRuntimeContext {
    TransformRuntimeContext {
        image_transform_cache: state.image_transform_cache.clone(),
        http_client: state.http_clients.global_client(),
        upstream_provider_type: Some(target.provider_type),
        supports_explicit_cache_breakpoints: phase == Phase::Request
            && target.supports_explicit_cache_breakpoints,
    }
}

fn transform_apply_error(error: transforms::TransformError) -> AppError {
    AppError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "transform_apply_failed",
        error.to_string(),
    )
}

impl TransformPlan {
    pub(in crate::handlers) async fn apply_request(
        &self,
        state: &AppState,
        req: &mut urp::UrpRequest,
    ) -> AppResult<()> {
        self.apply_once(state, transforms::UrpData::Request(req), Phase::Request)
            .await
    }

    pub(in crate::handlers) async fn apply_response(
        &self,
        state: &AppState,
        resp: &mut urp::UrpResponse,
    ) -> AppResult<()> {
        self.apply_once(state, transforms::UrpData::Response(resp), Phase::Response)
            .await
    }

    async fn apply_once(
        &self,
        state: &AppState,
        data: transforms::UrpData<'_>,
        phase: Phase,
    ) -> AppResult<()> {
        if !self.has_phase(phase) {
            return Ok(());
        }
        self.apply(data, phase, &transform_context(state, self.target, phase))
            .await
            .map_err(transform_apply_error)
    }

    pub(in crate::handlers) fn requires_buffered_response_stream(
        &self,
        downstream: DownstreamProtocol,
    ) -> bool {
        !matches!(downstream, DownstreamProtocol::Responses)
            && self
                .rules()
                .any(|(_, id, phase)| phase == Phase::Response && id == "image_markdown_to_output")
    }
}

pub(in crate::handlers) enum StreamEventBatch {
    One(Box<urp::UrpStreamEvent>),
    Many(Vec<urp::UrpStreamEvent>),
}

/// Pre-compiled per-stream transform & reasoning-envelope processor.
/// Zero per-event allocations when no response transforms apply and the event
/// does not carry reasoning/signature envelope state.
pub(in crate::handlers) struct StreamTransformPipeline {
    steps: Vec<transforms::CompiledStreamTransform>,
    context: Option<transforms::TransformRuntimeContext>,
    reasoning_envelope: Option<(String, String)>,
    reasoning_envelope_state: urp::ReasoningEnvelopeStreamState,
}

impl StreamTransformPipeline {
    pub(in crate::handlers) fn new(
        state: &AppState,
        plan: TransformPlan,
        reasoning_envelope: Option<(String, String)>,
    ) -> Self {
        let target = plan.target;
        let steps = plan.into_stream_steps();
        let context =
            (!steps.is_empty()).then(|| transform_context(state, target, Phase::Response));
        Self {
            steps,
            context,
            reasoning_envelope,
            reasoning_envelope_state: urp::ReasoningEnvelopeStreamState::default(),
        }
    }

    pub(in crate::handlers) async fn process(
        &mut self,
        event: urp::UrpStreamEvent,
    ) -> AppResult<StreamEventBatch> {
        // Fast path: text/tool-argument/refusal deltas never participate in
        // reasoning-envelope assembly. Skip Vec allocation when no response
        // transforms are active.
        let needs_envelope = self.reasoning_envelope.is_some()
            && !matches!(
                &event,
                urp::UrpStreamEvent::ResponseStart { .. }
                    | urp::UrpStreamEvent::ProviderControl { .. }
                    | urp::UrpStreamEvent::Error { .. }
                    | urp::UrpStreamEvent::NodeDelta {
                        delta: urp::NodeDelta::Text { .. }
                            | urp::NodeDelta::Refusal { .. }
                            | urp::NodeDelta::ToolCallArguments { .. }
                            | urp::NodeDelta::Image { .. }
                            | urp::NodeDelta::Audio { .. }
                            | urp::NodeDelta::ProviderItem { .. },
                        ..
                    }
                    | urp::UrpStreamEvent::NodeStart {
                        header: urp::NodeHeader::Text { .. }
                            | urp::NodeHeader::Audio { .. }
                            | urp::NodeHeader::File { .. }
                            | urp::NodeHeader::Refusal { .. }
                            | urp::NodeHeader::ProviderItem { .. }
                            | urp::NodeHeader::ToolResult { .. }
                            | urp::NodeHeader::NextDownstreamEnvelopeExtra,
                        ..
                    }
                    | urp::UrpStreamEvent::NodeDone {
                        node: urp::Node::Text { .. }
                            | urp::Node::Audio { .. }
                            | urp::Node::File { .. }
                            | urp::Node::Refusal { .. }
                            | urp::Node::ProviderItem { .. }
                            | urp::Node::ToolResult { .. }
                            | urp::Node::NextDownstreamEnvelopeExtra { .. },
                        ..
                    }
            );
        if !needs_envelope && self.steps.is_empty() {
            return Ok(StreamEventBatch::One(Box::new(event)));
        }
        let enveloped_events = if needs_envelope {
            let (provider_type, upstream_model) = self
                .reasoning_envelope
                .as_ref()
                .expect("checked reasoning_envelope.is_some()");
            self.reasoning_envelope_state
                .wrap_event(event, provider_type, upstream_model)
                .map_err(reasoning_envelope_io_error)?
        } else {
            vec![event]
        };
        if self.steps.is_empty() {
            return Ok(StreamEventBatch::Many(enveloped_events));
        }
        let context = self
            .context
            .as_ref()
            .expect("context present when steps non-empty");
        let mut out = Vec::with_capacity(enveloped_events.len());
        for event in enveloped_events {
            let transformed = transforms::apply_compiled_stream_transforms(
                event,
                &mut self.steps,
                Phase::Response,
                context,
            )
            .await
            .map_err(transform_apply_error)?;
            out.extend(transformed);
        }
        Ok(StreamEventBatch::Many(out))
    }
}

pub(in crate::handlers) async fn transform_urp_stream(
    mut pipeline: StreamTransformPipeline,
    mut rx: mpsc::Receiver<urp::UrpStreamEvent>,
    tx: mpsc::Sender<urp::UrpStreamEvent>,
) -> AppResult<()> {
    while let Some(event) = rx.recv().await {
        match pipeline.process(event).await? {
            StreamEventBatch::One(event) => {
                tx.send(*event).await.map_err(|_| {
                    AppError::new(
                        StatusCode::BAD_GATEWAY,
                        "stream_transform_failed",
                        "failed to forward transformed stream event",
                    )
                })?;
            }
            StreamEventBatch::Many(events) => {
                for event in events {
                    tx.send(event).await.map_err(|_| {
                        AppError::new(
                            StatusCode::BAD_GATEWAY,
                            "stream_transform_failed",
                            "failed to forward transformed stream event",
                        )
                    })?;
                }
            }
        }
    }
    Ok(())
}
