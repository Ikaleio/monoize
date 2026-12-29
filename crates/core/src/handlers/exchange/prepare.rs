//! Makes the request fit one channel: what belongs to another account leaves it, the rules run, and
//! the encoder writes the body.

use super::errors::Failure;
use super::shaping::{Shaper, media_failed, rule_failed};
use super::*;
use crate::capture::{AttemptInfo, AttemptRecorder, transform_chain};
use crate::media::{MediaRuntime, scope};
use crate::monoize_routing::ResponsesDialect;
use crate::transforms::TransformTarget;
use crate::transforms::{Context, Plan, RuleSets};
use crate::upstream_websocket::{CachedInputPrefix, PrefixEncodeTarget};
use crate::urp::{
    ForwardPolicy, Losses, PersistentReasoning, Protocol, Target,
    codec::Upstream,
    codec::images::{Body, Operation},
    compat::{self, request::Route, tools::Aliases},
    remote,
};

/// A request on the wire format of its upstream, and what the answer needs later.
pub(super) struct Prepared {
    pub(super) body: Body,
    pub(super) path: String,
    pub(super) model: String,
    /// Whether the upstream answers in pieces, which is not always what the client asked for.
    pub(super) is_stream: bool,
    pub(super) cached_prefix: Option<CachedInputPrefix>,
    pub(super) replay: Option<Box<Request>>,
    pub(super) shaper: Shaper,
    pub(super) tap: Option<AttemptRecorder>,
}

impl Call {
    pub(super) async fn prepare(
        &self,
        attempt: &mut MonoizeAttempt,
        mut request: Request,
        record: Option<&mut dyn RequestRecord>,
    ) -> Result<Prepared, Failure> {
        attempt.upstream_model.clone_into(&mut request.model);
        self.keep_image_intent(attempt, &mut request);
        self.isolate(attempt, &mut request);
        if self.client == DownstreamProtocol::Images
            && attempt.provider_type == ProviderType::Responses
        {
            // An image takes minutes, and only a stream keeps the connection open for so long.
            request.stream = Some(true);
        }
        let (mut plan, context) = self.rules(attempt)?;
        let ran = plan.request(&mut request, &context).await;
        ran.map_err(rule_failed)?;
        self.change_media(attempt, &mut request).await?;
        self.fit_mask(attempt, &mut request).await?;
        validate_media_request_route(&request, attempt, self.client)?;
        self.demand_state(attempt, &mut request);

        let mut losses = match attempt.provider_type.wire() {
            Some(target) => Losses::of(&request, target),
            None => Losses::default(),
        };
        let aliases = self.adapt(attempt, &mut request, &mut losses)?;
        self.compaction_headers(attempt, &request);
        // Preserve only a request that can need negotiation, after the operator's rules. Those
        // rules and any external calls they make must run once, even on a signature refusal.
        let replay = (record.is_some() && self.may_retry_reasoning(attempt, &request))
            .then(|| Box::new(request.clone()));
        if let Some(record) = record {
            record.prepared(attempt, &request);
        }
        let is_stream = request.stream == Some(true);
        let model = request.model.clone();
        let encoded = self.encode(attempt, request, &mut losses);
        if !losses.is_empty() {
            tracing::debug!(
                channel_id = %attempt.channel_id,
                request_id = self.request_id,
                ?losses,
                "left out of the request"
            );
        }
        let (body, cached_prefix) = encoded?;
        if let Some(protocol) = attempt.provider_type.wire() {
            attempt.requested_service = codecs::sent_service(protocol, &body);
        }
        let path = self.path(attempt, &model, is_stream, body.operation());
        let tap = self.capture.as_ref().map(|capture| {
            capture.clone().attempt(AttemptInfo {
                number: 0,
                provider_id: attempt.provider_id.clone(),
                channel_id: attempt.channel_id.clone(),
                provider_type: attempt.provider_type,
                upstream_model: model.clone(),
                transforms: transform_chain(&plan),
            })
        });
        Ok(Prepared {
            shaper: Shaper::new(self, attempt, &plan, &context, aliases),
            replay,
            body,
            path,
            model,
            is_stream,
            cached_prefix,
            tap,
        })
    }

    // Gemini can ask for an image by model name alone. After a redirect the name
    // on the other protocol may no longer imply an image, including on a URP hop.
    fn keep_image_intent(&self, attempt: &MonoizeAttempt, request: &mut Request) {
        let Some(source) = self.auth.requested_model.as_deref() else {
            return;
        };
        if attempt.provider_type == ProviderType::Gemini
            || attempt.source_protocol(self.client) != DownstreamProtocol::Gemini
            || request.image_generation.is_some()
            || !request.output_modalities.is_empty()
        {
            return;
        }
        let original = attempt
            .snapshot
            .catalog
            .resolve(Some(Protocol::Gemini), None, source, None);
        if original.capabilities.image_output {
            request.image_generation = Some(Default::default());
            request.output_modalities = vec![urp::Modality::Text, urp::Modality::Image];
        }
    }

    fn compaction_headers(&self, attempt: &mut MonoizeAttempt, request: &Request) {
        if attempt.provider_type != ProviderType::Messages
            || attempt.source_protocol(self.client) != DownstreamProtocol::Responses
        {
            return;
        }
        let block = request.input.iter().find_map(|node| match &node.kind {
            urp::Kind::Compaction(block) => Some(block),
            _ => None,
        });
        let summarize = matches!(
            request.compaction,
            Some(urp::Compact::Now { .. } | urp::Compact::Window)
        );
        let beta = &mut attempt.client_anthropic_headers.beta;
        if summarize || block.is_some() {
            beta.push("compact-2026-09-04".into());
        }
        if block.is_some_and(|block| !block.tool_changes.is_empty()) {
            beta.push("inline-tools-2026-09-15".into());
        }
    }

    /// The gateway keeps the history of Responses clients itself, and the ids that it handed out
    /// mean nothing to an upstream. Nor may a client name a response of another tenant there.
    fn isolate(&self, attempt: &MonoizeAttempt, request: &mut Request) {
        let client = attempt.source_protocol(self.client);
        let is_responses = attempt.provider_type == ProviderType::Responses;
        if attempt.provider_type == ProviderType::Urp
            || !(is_responses || client == DownstreamProtocol::Responses)
        {
            return;
        }
        let history = &mut request.history;
        history.previous_id = None;
        let is_codex = attempt.responses.dialect == ResponsesDialect::Codex;
        history.store = match is_responses {
            false => None,
            true if is_codex || client != DownstreamProtocol::Responses => Some(false),
            true => Some(history.store.unwrap_or(false)),
        };
        if is_responses && is_codex {
            // The subscription backend only streams, and takes a single stream option.
            request.stream = Some(true);
            request.stream_usage = None;
            if let Some(native) = &mut request.native {
                native.retain_unknown(|path, value| match value {
                    Value::Object(options) if path == "stream_options" => {
                        options.retain(|name, _| name == "reasoning_summary_delivery");
                        !options.is_empty()
                    }
                    _ => true,
                });
            }
        }
    }

    fn rules(&self, attempt: &MonoizeAttempt) -> AppResult<(Plan, Arc<Context>)> {
        let target = TransformTarget {
            provider_type: attempt.provider_type,
            supports_explicit_cache_breakpoints: attempt.supports_explicit_cache_breakpoints(),
        };
        let sets = RuleSets {
            provider: attempt.provider_transforms(),
            global: &attempt.runtime().global_transforms,
            api_key: &self.auth.transforms,
        };
        let scripts = self.state.transform_snapshot();
        let plan =
            Plan::new(sets, scripts.as_deref(), &self.logical_model, target).map_err(|error| {
                AppError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "transform_init_failed",
                    error.to_string(),
                )
            })?;
        let context = Context {
            username: self.auth.username.clone(),
            api_key_id: self.auth.api_key_id.clone(),
            target,
            http: Some(self.state.http_clients.untrusted_client()),
        };
        Ok((plan, Arc::new(context)))
    }

    async fn change_media(&self, attempt: &MonoizeAttempt, request: &mut Request) -> AppResult<()> {
        let global = &attempt.runtime().global_media_policy;
        let provider = &attempt.provider().media_policy;
        if global.is_empty() && provider.is_empty() {
            return Ok(());
        }
        let runtime = MediaRuntime {
            cache: &self.state.image_transform_cache,
            http: &self.state.http_clients.untrusted_client(),
        };
        crate::media::apply_request(&[global, provider], &self.logical_model, request, runtime)
            .await
            .map_err(media_failed)
    }

    /// The mask of an image edit in the kind that the target reads.
    async fn fit_mask(&self, attempt: &MonoizeAttempt, request: &mut Request) -> AppResult<()> {
        let Some(protocol) = attempt.provider_type.wire() else {
            return Ok(());
        };
        let fitted = crate::media::mask::fit(request, protocol).await;
        fitted.map_err(AppError::from)
    }

    /// A socket keeps the conversation of its client. It asks a Responses upstream for the encrypted
    /// reasoning, whatever a rule made of the request, because a later turn can move elsewhere.
    /// Another Monoize may pick such an upstream.
    fn demand_state(&self, attempt: &MonoizeAttempt, request: &mut Request) {
        let Some(turn) = &self.turn else {
            return;
        };
        if turn.encrypted_include_added && !turn.warmup {
            let wanted = matches!(
                attempt.provider_type,
                ProviderType::Responses | ProviderType::Urp
            );
            if wanted || request.reasoning.is_some() {
                let reasoning = request.reasoning.get_or_insert_default();
                reasoning.encrypted = wanted.then_some(true);
            }
        }
        if attempt.provider_type == ProviderType::Responses {
            // `adapt` drops these calls. A client that answers them later still continues the turn.
            let calls = sockets::unanswered_calls(request);
            turn.state.set_unanswered_calls(calls);
        }
    }

    /// Replaces what the model or the protocol does not have. Another Monoize does this itself, for
    /// the upstream that it picks.
    fn adapt(
        &self,
        attempt: &MonoizeAttempt,
        request: &mut Request,
        losses: &mut Losses,
    ) -> Result<Aliases, Failure> {
        let Some(protocol) = attempt.provider_type.wire() else {
            return Ok(Aliases::default());
        };
        let target = Target {
            protocol,
            dialect: attempt.chat_dialect,
        };
        check_persistence(attempt, request)?;
        let client = attempt.source_protocol(self.client);
        let names_issuers = self.auth.reasoning_envelope_enabled;
        let route = Route {
            target,
            capabilities: capabilities_of(attempt)?,
            catalog: &attempt.snapshot.catalog,
            tool_rules: &attempt.runtime().protocol_tool_rules,
            logical_model: &attempt.logical_model,
            foreign_client: !client.is_same_family(attempt.provider_type),
            sealed_by: (names_issuers || self.client != DownstreamProtocol::Urp)
                .then_some(attempt.upstream_model.as_str()),
            names_issuers,
        };
        let aliases = compat::request::prepare(request, &route, losses).map_err(AppError::from)?;
        if self.auth.portable_reasoning
            && names_issuers
            && self.client.wire() == Some(protocol)
            && matches!(
                protocol,
                Protocol::Messages | Protocol::Responses | Protocol::Gemini
            )
            && !attempt.native_reasoning(self.client)
        {
            // A raw vendor signature has no model label. Never send it to an unrelated model
            // that happens to accept the same protocol. A returned envelope has an issuer.
            compat::request::drop_reasoning(request, losses, |state| {
                state.is_some_and(|s| s.origin == protocol && s.model.is_none())
            });
        }
        let forwarding = &attempt.provider().forwarding;
        let policy = ForwardPolicy {
            target,
            allowed: &forwarding.allowed,
            blocked: &forwarding.blocked,
            fallback: forwarding.fallback,
        };
        policy.apply(request, losses);
        Ok(aliases)
    }

    pub(super) fn encode(
        &self,
        attempt: &mut MonoizeAttempt,
        mut request: Request,
        losses: &mut Losses,
    ) -> Result<(Body, Option<CachedInputPrefix>), Failure> {
        let json = |value| Body::Json {
            operation: Operation::Generation,
            value,
        };
        let Some(protocol) = attempt.provider_type.wire() else {
            attempt.requested_service.clone_from(&request.service);
            let origin = attempt.relayed_origin(self.client, self.gemini_v1);
            // The far server has accounts of its own.
            scope::forget_account(&mut request);
            return Ok((json(remote::encode_request(request, origin)), None));
        };
        let upstream = Upstream {
            dialect: attempt.chat_dialect,
            capabilities: capabilities_of(attempt)?,
            budgets: &attempt.runtime().reasoning_budget_tiers,
        };
        if protocol != Protocol::Responses {
            let body = codecs::encode_request(protocol, request, &upstream, losses);
            return Ok((body.map_err(AppError::from)?, None));
        }
        let target = PrefixEncodeTarget {
            auth: &self.auth,
            channel_id: &attempt.channel_id,
            options: attempt.responses,
            identity: sockets::ws_turn_prefix_identity(self.sockets.transport, self.turn.as_ref()),
        };
        let encoded =
            sockets::encode_responses_with_prefix_cache(request, &upstream, losses, target);
        let (mut body, prefix) = encoded.map_err(AppError::from)?;
        let metadata = self
            .turn
            .as_ref()
            .and_then(|turn| turn.client_metadata.as_ref());
        if let (Some(metadata), Some(body)) = (metadata, body.as_object_mut()) {
            body.entry("client_metadata")
                .or_insert_with(|| metadata.clone());
        }
        Ok((json(body), prefix))
    }

    fn path(
        &self,
        attempt: &MonoizeAttempt,
        model: &str,
        is_stream: bool,
        operation: Operation,
    ) -> String {
        let upstream = attempt.provider_type;
        match upstream {
            ProviderType::Responses if self.controls.compaction == Some(urp::Compact::Window) => {
                "/v1/responses/compact".to_owned()
            }
            ProviderType::OpenaiImage if operation == Operation::Edit => {
                "/v1/images/edits".to_owned()
            }
            ProviderType::Gemini if is_stream && self.asks_for_array(attempt) => {
                let model = gemini_upstream_model(model);
                gemini_model_path_with_version(model, "streamGenerateContent", self.gemini_v1)
            }
            _ => upstream_path_for_request(upstream, model, is_stream, self.gemini_v1),
        }
    }

    /// Whether Gemini should stream a JSON array, which is what it does without `alt=sse`. A channel
    /// decides that with an `Accept` header of its own, and otherwise the client.
    fn asks_for_array(&self, attempt: &MonoizeAttempt) -> bool {
        let headers = attempt.extra_headers.iter().flatten();
        let mut accepted = headers
            .filter(|(name, _)| name.eq_ignore_ascii_case("accept"))
            .flat_map(|(_, value)| value.split(','))
            .map(|media| media.split(';').next().unwrap_or_default().trim());
        let pinned = accepted.find_map(|media| match media.to_ascii_lowercase().as_str() {
            "application/json" => Some(true),
            "text/event-stream" => Some(false),
            _ => None,
        });
        pinned.unwrap_or(self.gemini_array)
    }
}

/// Persistent reasoning comes in two contracts that do not translate into each other: the provider
/// keeps the clock, or the client does, as Codex. Another channel may have the right one.
fn check_persistence(attempt: &MonoizeAttempt, request: &Request) -> AppResult<()> {
    let is_codex = attempt.provider_type == ProviderType::Responses
        && attempt.responses.dialect == ResponsesDialect::Codex;
    let reasoning = request.reasoning.as_ref();
    let message = match reasoning.and_then(|reasoning| reasoning.persistent.as_ref()) {
        Some(PersistentReasoning::Hosted { .. }) if is_codex => {
            "Persistent reasoning with the hosted clock requires a Standard Responses upstream. The selected Codex channel cannot preserve the deadline."
        }
        Some(PersistentReasoning::Client) if !is_codex => {
            "A Codex persistent reasoning turn requires a Codex Responses upstream. The selected channel cannot preserve the client-owned deadline."
        }
        _ => return Ok(()),
    };
    let mut error = AppError::new(
        StatusCode::BAD_REQUEST,
        "unsupported_persistent_reasoning",
        message,
    );
    error.target_capability = true;
    Err(error)
}

fn capabilities_of(
    attempt: &MonoizeAttempt,
) -> AppResult<&crate::urp::capabilities::ResolvedModelCapabilities> {
    attempt.resolved_capabilities().ok_or_else(|| {
        AppError::new(
            StatusCode::BAD_REQUEST,
            "provider_type_not_supported",
            "decision channels serve only decision endpoints",
        )
    })
}
