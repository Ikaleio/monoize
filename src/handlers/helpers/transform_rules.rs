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

fn transform_context(target: TransformTarget, phase: Phase) -> TransformRuntimeContext {
    TransformRuntimeContext {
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
        let ctx = transform_context(self.target, phase);
        if !self.has_custom_phase(phase) {
            return self
                .apply_sync(data, phase, &ctx)
                .map_err(transform_apply_error);
        }
        let http = state.http_clients.untrusted_client();
        self.apply(data, phase, &ctx, Some(&http))
            .await
            .map_err(transform_apply_error)
    }
}

pub(in crate::handlers) enum StreamEventBatch {
    One(Box<urp::UrpStreamEvent>),
    Many(Vec<urp::UrpStreamEvent>),
}

/// Pre-compiled per-stream capability normalizer, reasoning-envelope wrapper,
/// response media processor, and policy transform pipeline.
pub(in crate::handlers) struct StreamTransformPipeline {
    capability_normalizer: Option<urp::compat::CapabilityStreamNormalizer>,
    reasoning_envelope: Option<(String, String)>,
    reasoning_envelope_state: urp::ReasoningEnvelopeStreamState,
    media_stream: Option<crate::media::ResponseMediaStream>,
    image_cache: Arc<crate::image_transform_cache::ImageTransformCache>,
    http_client: Option<crate::ssrf::UntrustedHttpClient>,
    steps: Vec<transforms::CompiledStreamTransform>,
    context: Option<transforms::TransformRuntimeContext>,
}

impl StreamTransformPipeline {
    pub(in crate::handlers) fn new(
        state: &AppState,
        attempt: &MonoizeAttempt,
        auth: &crate::auth::AuthResult,
        model: &str,
        plan: TransformPlan,
        reasoning_envelope: Option<(String, String)>,
    ) -> Self {
        let capability_normalizer = attempt
            .resolved_capabilities()
            .map(|(_, caps)| urp::compat::CapabilityStreamNormalizer::new(caps))
            .filter(urp::compat::CapabilityStreamNormalizer::has_work);
        let media = super::build_response_media_stream(attempt, auth, model);
        let media_stream = media.has_work().then_some(media);
        let needs_http = media_stream.is_some() || plan.has_custom_phase(Phase::Response);
        let target = plan.target;
        let steps = plan.into_stream_steps();
        let context = (!steps.is_empty()).then(|| transform_context(target, Phase::Response));
        Self {
            capability_normalizer,
            reasoning_envelope,
            reasoning_envelope_state: urp::ReasoningEnvelopeStreamState::default(),
            media_stream,
            image_cache: state.image_transform_cache.clone(),
            http_client: needs_http.then(|| state.http_clients.untrusted_client()),
            steps,
            context,
        }
    }

    pub(in crate::handlers) fn has_work(&self) -> bool {
        self.capability_normalizer.is_some()
            || self.reasoning_envelope.is_some()
            || self.media_stream.is_some()
            || !self.steps.is_empty()
    }

    pub(in crate::handlers) async fn process(
        &mut self,
        event: urp::UrpStreamEvent,
    ) -> AppResult<StreamEventBatch> {
        if self.capability_normalizer.is_none()
            && self.media_stream.is_none()
            && self.steps.is_empty()
            && !self.event_needs_envelope(&event)
        {
            return Ok(StreamEventBatch::One(Box::new(event)));
        }
        let normalized = match self.capability_normalizer.as_mut() {
            Some(normalizer) => normalizer.normalize_event(event),
            None => vec![event],
        };
        let mut events = Vec::with_capacity(normalized.len());
        for event in normalized {
            if self.event_needs_envelope(&event) {
                let (provider_type, upstream_model) = self
                    .reasoning_envelope
                    .as_ref()
                    .expect("checked reasoning_envelope.is_some()");
                events.extend(
                    self.reasoning_envelope_state
                        .wrap_event(event, provider_type, upstream_model)
                        .map_err(reasoning_envelope_io_error)?,
                );
            } else {
                events.push(event);
            }
        }
        if let Some(media) = self.media_stream.as_mut() {
            let http = self
                .http_client
                .as_ref()
                .expect("http client initialized for media");
            let runtime = crate::media::MediaRuntime {
                cache: &self.image_cache,
                http,
            };
            for event in &mut events {
                media.apply(event, runtime).await.map_err(|err| {
                    AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "media_apply_failed", err)
                })?;
            }
        }
        if self.steps.is_empty() {
            return Ok(StreamEventBatch::Many(events));
        }
        let context = self
            .context
            .as_ref()
            .expect("context present when steps non-empty");
        let mut out = Vec::with_capacity(events.len());
        for event in events {
            let transformed = transforms::apply_compiled_stream_transforms(
                event,
                &mut self.steps,
                Phase::Response,
                context,
                self.http_client.as_ref(),
            )
            .await
            .map_err(transform_apply_error)?;
            out.extend(transformed);
        }
        Ok(StreamEventBatch::Many(out))
    }

    fn event_needs_envelope(&self, event: &urp::UrpStreamEvent) -> bool {
        self.reasoning_envelope.is_some()
            && !matches!(
                event,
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
            )
    }
}

pub(in crate::handlers) async fn apply_ingress_media(
    state: &AppState,
    auth: &crate::auth::AuthResult,
    req: &mut urp::UrpRequest,
) -> AppResult<()> {
    let global = &state.request_config().runtime.global_media_policy;
    if auth.media_policy.is_empty() && global.is_empty() {
        return Ok(());
    }
    let model = req.model.clone();
    let http = state.http_clients.untrusted_client();
    crate::media::apply_request_media(
        &[&auth.media_policy, global],
        &model,
        req,
        crate::media::MediaRuntime {
            cache: &state.image_transform_cache,
            http: &http,
        },
    )
    .await
    .map_err(|err| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "media_apply_failed", err))
}

pub(in crate::handlers) async fn apply_provider_request_media(
    state: &AppState,
    attempt: &MonoizeAttempt,
    model: &str,
    req: &mut urp::UrpRequest,
) -> AppResult<()> {
    let policy = &attempt.provider().media_policy;
    if policy.is_empty() {
        return Ok(());
    }
    let http = state.http_clients.untrusted_client();
    crate::media::apply_request_media(
        &[policy],
        model,
        req,
        crate::media::MediaRuntime {
            cache: &state.image_transform_cache,
            http: &http,
        },
    )
    .await
    .map_err(|err| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "media_apply_failed", err))
}

pub(in crate::handlers) async fn apply_attempt_response_media(
    state: &AppState,
    attempt: &MonoizeAttempt,
    auth: &crate::auth::AuthResult,
    model: &str,
    resp: &mut urp::UrpResponse,
) -> AppResult<()> {
    let provider = &attempt.provider().media_policy;
    let global = &attempt.runtime().global_media_policy;
    if provider.is_empty() && global.is_empty() && auth.media_policy.is_empty() {
        return Ok(());
    }
    let http = state.http_clients.untrusted_client();
    crate::media::apply_response_media(
        &[provider, global, &auth.media_policy],
        model,
        resp,
        crate::media::MediaRuntime {
            cache: &state.image_transform_cache,
            http: &http,
        },
    )
    .await
    .map_err(|err| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "media_apply_failed", err))
}

pub(in crate::handlers) fn build_response_media_stream(
    attempt: &MonoizeAttempt,
    auth: &crate::auth::AuthResult,
    model: &str,
) -> crate::media::ResponseMediaStream {
    let provider = &attempt.provider().media_policy;
    let global = &attempt.runtime().global_media_policy;
    if provider.is_empty() && global.is_empty() && auth.media_policy.is_empty() {
        return crate::media::ResponseMediaStream::default();
    }
    crate::media::ResponseMediaStream::new(&[provider, global, &auth.media_policy], model)
}

pub(in crate::handlers) fn resolve_attempt_downstream_wire(
    attempt: &MonoizeAttempt,
    auth: &crate::auth::AuthResult,
    downstream: DownstreamProtocol,
    model: &str,
) -> urp::wire_options::ResolvedDownstreamWire {
    let mut wire = urp::wire_options::DownstreamWireOptions::resolve_layers(
        &[
            &attempt.provider().downstream_wire,
            &attempt.runtime().global_downstream_wire,
            &auth.downstream_wire,
        ],
        model,
    );
    if matches!(
        attempt.provider_type,
        ProviderType::OpenaiImage | ProviderType::OpenrouterImage
    ) && matches!(
        downstream,
        DownstreamProtocol::ChatCompletions | DownstreamProtocol::AnthropicMessages
    ) {
        wire.assistant_images_to_markdown = true;
        wire.strip_converted_assistant_images = true;
    }
    wire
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
