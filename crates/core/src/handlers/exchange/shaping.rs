//! Everything that changes an answer between the decoder of the upstream and the encoder of the
//! client, for a stream and for a complete response alike.

use super::*;
use crate::media::MediaRuntime;
use crate::transforms::{Context, OutputPlan, Plan};
use crate::urp::{
    Response, StreamEvent,
    compat::output::{client_rules, upstream_rules},
    compat::{self, wire::ResolvedDownstreamWire},
};

pub(super) struct Shaper {
    /// Undoes what the request needed for this upstream, and repairs its habits.
    upstream: OutputPlan,
    media: crate::media::Output,
    /// The rules of the operator and of the API key.
    rules: OutputPlan,
    /// Puts the answer into the form that this client wants.
    client: OutputPlan,
    cache: Arc<crate::image_transform_cache::ImageTransformCache>,
    http: crate::ssrf::UntrustedHttpClient,
}

impl Shaper {
    pub(super) fn new(
        call: &Call,
        attempt: &MonoizeAttempt,
        plan: &Plan,
        context: &Context,
        aliases: compat::tools::Aliases,
    ) -> Self {
        let sealed_by = call
            .auth
            .reasoning_envelope_enabled
            .then_some(attempt.upstream_model.as_str());
        let upstream = match attempt.resolved_capabilities() {
            Some(capabilities) => {
                let native = call.auth.portable_reasoning && attempt.native_reasoning(call.client);
                upstream_rules(capabilities, aliases, sealed_by, native)
            }
            None => Vec::new(),
        };
        let wire = call.client_options(attempt);
        let client = call.client.wire().map(|client| client_rules(client, &wire));
        let policies = [
            &attempt.runtime().global_media_policy,
            &call.auth.media_policy,
        ];
        Self {
            upstream: upstream.into(),
            media: crate::media::Output::new(&policies, &call.logical_model),
            rules: plan.output(context),
            client: client.unwrap_or_default().into(),
            cache: call.state.image_transform_cache.clone(),
            http: call.state.http_clients.untrusted_client(),
        }
    }

    pub(super) async fn response(&mut self, response: Response) -> AppResult<Response> {
        let mut response = self
            .upstream
            .response(response)
            .await
            .map_err(rule_failed)?;
        if self.media.has_work() {
            let runtime = MediaRuntime {
                cache: &self.cache,
                http: &self.http,
            };
            let changed = self.media.response(response, runtime).await;
            response = changed.map_err(media_failed)?;
        }
        let response = self.rules.response(response).await.map_err(rule_failed)?;
        self.client.response(response).await.map_err(rule_failed)
    }

    pub(super) async fn checkpoint(
        &mut self,
        response: Response,
        history: Option<&mut responses_history::HistoryContext>,
        model: &str,
    ) -> AppResult<Response> {
        let mut response = self.response(response).await?;
        urp::codec::responses::checkpoint(&mut response, model)?;
        if let Some(history) = history {
            history.response(&mut response);
        }
        urp::codec::responses::seal_checkpoint(&mut response, model)?;
        Ok(response)
    }

    pub(super) async fn events(&mut self, events: Vec<StreamEvent>) -> AppResult<Vec<StreamEvent>> {
        let mut events = self.upstream.events(events).await.map_err(rule_failed)?;
        if self.media.has_work() {
            let runtime = MediaRuntime {
                cache: &self.cache,
                http: &self.http,
            };
            events = self
                .media
                .events(events, runtime)
                .await
                .map_err(media_failed)?;
        }
        let events = self.rules.events(events).await.map_err(rule_failed)?;
        self.client.events(events).await.map_err(rule_failed)
    }
}

impl Call {
    /// How this client wants its answers.
    pub(super) fn client_options(&self, attempt: &MonoizeAttempt) -> ResolvedDownstreamWire {
        let mut options = compat::wire::resolve_client_wire_for_request(
            &attempt.runtime().global_downstream_wire,
            &self.auth.downstream_wire,
            &self.logical_model,
        );
        // Neither client protocol has a place for an image in an answer.
        options.assistant_images_to_markdown |= matches!(
            attempt.provider_type,
            ProviderType::OpenaiImage | ProviderType::OpenrouterImage
        ) && matches!(
            self.client,
            DownstreamProtocol::ChatCompletions | DownstreamProtocol::AnthropicMessages
        );
        options
    }
}

pub(super) fn rule_failed(error: crate::transforms::TransformError) -> AppError {
    AppError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "transform_apply_failed",
        error.to_string(),
    )
}

pub(super) fn media_failed(error: String) -> AppError {
    AppError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "media_apply_failed",
        error,
    )
}
