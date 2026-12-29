//! Asks a channel a tiny question to see whether it works.

use super::exchange::codecs;
use super::*;
use crate::monoize_routing::{ChannelProbe, MonoizeChannel};
use crate::payload::JsonKind;
use crate::transforms::TransformTarget;
use crate::transforms::{Context, Plan, RuleSets};
use crate::upstream::reader::{EventReader, Source};
use crate::urp::{
    ApiError, ForwardPolicy, Losses, Node, Request, Response, Role, ServerHistory, Status, Target,
    Transcript, Usage,
    codec::{Upstream, images::Body},
    compat::request::{Route, prepare},
    remote,
};

pub struct ChannelProbeOutcome {
    pub ok: bool,
    pub usage: Option<Usage>,
    pub http_status: Option<u16>,
    pub retry_after_seconds: Option<u16>,
    pub failure_class: Option<RetryableFailureClass>,
    pub error_code: Option<String>,
    pub error_type: Option<String>,
    pub error: Option<String>,
}

pub struct ProbeFailure {
    code: Option<String>,
    error_type: Option<String>,
    message: String,
}

impl ProbeFailure {
    fn new(code: &str, error_type: &str, message: String) -> Self {
        Self {
            code: Some(code.to_owned()),
            error_type: Some(error_type.to_owned()),
            message,
        }
    }

    /// The connection broke in the middle of the answer.
    fn from_transport(error: AppError) -> Self {
        let error = error.into_inner();
        Self {
            code: error.upstream_code.or(Some(error.code)),
            error_type: error.upstream_type.or(Some(error.error_type)),
            message: error.message,
        }
    }

    fn preparation(
        provider: &MonoizeProvider,
        channel: &MonoizeChannel,
        probe: ChannelProbe<'_>,
        stage: &str,
        code: &str,
        detail: &str,
    ) -> Self {
        tracing::warn!(channel_id = %channel.id, provider = %provider.name,
            probe_model = %probe.logical_model, stage, error = %detail, "probe request preparation failed");
        Self::new(
            code,
            "probe_preparation_error",
            format!("probe request {stage} failed: {detail}"),
        )
    }

    pub fn into_outcome(self) -> ChannelProbeOutcome {
        ProbeResponse::default().finish(Err(self))
    }
}

/// A question to a model, as opposed to a picture or a decision.
struct Completion {
    model: String,
    is_stream: bool,
}

pub struct PreparedProbe {
    request: reqwest::RequestBuilder,
    completion: Option<Completion>,
    provider_type: ProviderType,
    failure_classification_rules: crate::monoize_routing::failures::CompiledFailureRules,
}

impl PreparedProbe {
    pub fn is_stream(&self) -> bool {
        let completion = self.completion.as_ref();
        completion.is_some_and(|completion| completion.is_stream)
    }

    pub fn upstream_model(&self) -> Option<&str> {
        let completion = self.completion.as_ref();
        completion.map(|completion| completion.model.as_str())
    }

    pub async fn send(self, timeout_ms: u64) -> ChannelProbeOutcome {
        let mut response = ProbeResponse::default();
        let result = tokio::time::timeout(
            Duration::from_millis(timeout_ms),
            self.decode(&mut response, timeout_ms),
        )
        .await
        .unwrap_or_else(|_| {
            let detail = format!("upstream probe timed out after {timeout_ms}ms");
            let message = match response.status.filter(|status| !status.is_success()) {
                Some(status) => format!("{} ({detail})", format_probe_http_error(status, "")),
                None => detail,
            };
            Err(ProbeFailure::new(
                "upstream_timeout",
                "transport_error",
                message,
            ))
        });
        response.finish(result)
    }

    async fn decode(
        self,
        meta: &mut ProbeResponse,
        timeout_ms: u64,
    ) -> Result<Option<Usage>, ProbeFailure> {
        let stream = self.is_stream();
        let response = upstream::send_request(self.request)
            .await
            .map_err(|error| {
                ProbeFailure::new(
                    "upstream_connection_failed",
                    "transport_error",
                    format!("connection failed: {}", error.message),
                )
            })?;
        let status = response.status();
        meta.status = Some(status);
        let upstream_response = upstream::FailureResponse::from_http(&response);
        meta.retry_after_seconds = upstream_response.retry_after_seconds();
        let rules = &self.failure_classification_rules;
        if !status.is_success() {
            let (body, _) = upstream::read_http_error_body(response).await;
            let info = serde_json::from_str::<Value>(&body)
                .ok()
                .map(|value| {
                    let error = upstream::reported_error_object(&value);
                    meta.failure_class = classify_reported_probe_error(rules, status, error);
                    upstream::extract_error_members(error)
                })
                .unwrap_or_default();
            return Err(ProbeFailure {
                code: info.code,
                error_type: info.error_type,
                message: format_probe_http_error(status, &body),
            });
        }

        if stream {
            let source = Source::http(self.provider_type, response, timeout_ms);
            let decoder = codecs::stream_decoder(self.provider_type.wire());
            let mut reader = EventReader::new(source, decoder, Instant::now(), Arc::default());
            let answer = reader
                .collect(Vec::new())
                .await
                .map_err(ProbeFailure::from_transport)?;
            let usage = reader.into_meter().usage;
            let answer = answer.map_err(|error| *error);
            return meta.judge(answer, rules).map(|()| usage);
        }
        let value = match upstream::read_json_body(response, JsonKind::Response).await {
            Ok(value) => value,
            // Native image and decision probes use 2xx as a connectivity signal.
            Err(err)
                if self.completion.is_none() && matches!(err.kind, UpstreamErrorKind::Http) =>
            {
                return Ok(None);
            }
            Err(err) if matches!(err.kind, UpstreamErrorKind::Network) => {
                return Err(ProbeFailure::new(
                    "upstream_connection_failed",
                    "transport_error",
                    format!("connection failed: {}", err.message),
                ));
            }
            Err(err) => {
                return Err(ProbeFailure::new(
                    "invalid_upstream_response",
                    "decode_error",
                    format!("invalid upstream JSON: {}", err.message),
                ));
            }
        };
        if self.completion.is_some() {
            let decoded = codecs::decode_response(self.provider_type.wire(), value);
            let answer = decoded.map_err(|error| {
                ProbeFailure::new(
                    "invalid_upstream_response",
                    "decode_error",
                    error.to_string(),
                )
            })?;
            let usage = answer.end.usage.clone();
            return meta.judge(Ok(answer), rules).map(|()| usage);
        }
        let signals = body_error_signals(&value);
        if classify_channel_health_failure(None, signals.0, signals.1).is_none() {
            return Ok(read_usage(&value));
        }
        meta.failure_class =
            classify_reported_probe_error(rules, status, upstream::reported_error_object(&value));
        Err(ProbeFailure {
            code: signals.0.map(str::to_owned),
            error_type: signals.1.map(str::to_owned),
            message: format_probe_http_error(status, &value.to_string()),
        })
    }
}

fn question(model: &str, stream: bool) -> Request {
    Request {
        model: model.to_owned(),
        input: Transcript::new([], [Node::text(Role::User, "hi")]),
        history: ServerHistory {
            store: Some(false),
            ..ServerHistory::default()
        },
        stream: Some(stream),
        max_output_tokens: Some(16),
        ..Request::default()
    }
}

/// The question as any other request of this channel would go out: after its rules, and in the
/// form that its model needs.
async fn prepare_completion_probe(
    state: &Gateway,
    provider: &MonoizeProvider,
    channel: &MonoizeChannel,
    probe: ChannelProbe<'_>,
    settings: &MonoizeRuntimeConfig,
    stream: bool,
) -> Result<(Completion, String, Value), ProbeFailure> {
    let provider_type = probe.provider_type;
    let preparation = |stage: &str, code: &str, detail: &str| {
        ProbeFailure::preparation(provider, channel, probe, stage, code, detail)
    };
    let mut request = question(probe.upstream_model, stream);
    let Some(protocol) = provider_type.wire() else {
        let completion = Completion {
            model: request.model.clone(),
            is_stream: stream,
        };
        let path = upstream_path_for_model(provider_type, &completion.model, stream);
        return Ok((completion, path, remote::encode_request(request, None)));
    };
    let catalog = state
        .capabilities
        .catalog()
        .await
        .map_err(|error| preparation("capabilities", "capability_store_error", &error))?;
    let mut capabilities = catalog
        .resolve(
            Some(protocol),
            Some(probe.chat_dialect),
            probe.upstream_model,
            None,
        )
        .capabilities;
    capabilities.apply_scoped_overrides(&settings.global_capability_overrides, probe.logical_model);
    capabilities.apply_scoped_overrides(&provider.capability_overrides, probe.logical_model);
    if let Some(patch) = &channel.model_capability_patch(probe.logical_model) {
        capabilities.apply_patch(patch);
    }

    let transform_target = TransformTarget {
        provider_type,
        supports_explicit_cache_breakpoints: capabilities.supports_explicit_cache_breakpoints,
    };
    let sets = RuleSets {
        provider: &provider.transforms,
        global: &settings.global_transforms,
        api_key: &[],
    };
    let scripts = state.transform_snapshot();
    let context = Context {
        username: None,
        api_key_id: None,
        target: transform_target,
        http: Some(state.http_clients.untrusted_client()),
    };
    let mut plan = Plan::new(
        sets,
        scripts.as_deref(),
        probe.logical_model,
        transform_target,
    )
    .map_err(|error| preparation("transform", "transform_init_failed", &error.to_string()))?;
    plan.request(&mut request, &Arc::new(context))
        .await
        .map_err(|error| preparation("transform", "transform_apply_failed", &error.to_string()))?;

    let target = Target {
        protocol,
        dialect: probe.chat_dialect,
    };
    let route = Route {
        target,
        capabilities: &capabilities,
        catalog: &catalog,
        tool_rules: &settings.protocol_tool_rules,
        logical_model: probe.logical_model,
        foreign_client: true,
        sealed_by: None,
        names_issuers: false,
    };
    let mut losses = Losses::default();
    prepare(&mut request, &route, &mut losses)
        .map_err(|error| preparation("capabilities", "invalid_request", &error.to_string()))?;
    let policy = ForwardPolicy {
        target,
        allowed: &provider.forwarding.allowed,
        blocked: &provider.forwarding.blocked,
        fallback: provider.forwarding.fallback,
    };
    policy.apply(&mut request, &mut losses);
    let completion = Completion {
        model: request.model.clone(),
        is_stream: request.stream == Some(true),
    };
    let upstream = Upstream {
        dialect: probe.chat_dialect,
        capabilities: &capabilities,
        budgets: &settings.reasoning_budget_tiers,
    };
    let body = codecs::encode_request(protocol, request, &upstream, &mut losses)
        .map_err(|error| preparation("encoding", "unsupported_content", &error.to_string()))?;
    let Body::Json { value: body, .. } = body else {
        unreachable!("only an image edit is a form");
    };
    let path = upstream_path_for_model(provider_type, &completion.model, completion.is_stream);
    Ok((completion, path, body))
}

pub async fn prepare_channel_probe(
    state: &Gateway,
    http: &reqwest::Client,
    provider: &MonoizeProvider,
    channel: &MonoizeChannel,
    probe: ChannelProbe<'_>,
    settings: &MonoizeRuntimeConfig,
    stream: bool,
) -> Result<PreparedProbe, ProbeFailure> {
    let provider_type = probe.provider_type;
    let preparation = |stage: &str, code: &str, detail: &str| {
        ProbeFailure::preparation(provider, channel, probe, stage, code, detail)
    };
    let session = crate::monoize_routing::is_direct_opencode_zen_url(&channel.base_url)
        .then_some("mono-probe");
    let (completion, path, body) = if probe.is_completion() {
        let (completion, path, body) =
            prepare_completion_probe(state, provider, channel, probe, settings, stream).await?;
        (Some(completion), path, body)
    } else {
        let (path, body) =
            native_probe_request(provider_type, probe.upstream_model).ok_or_else(|| {
                preparation(
                    "shaping",
                    "provider_type_not_supported",
                    "this API type does not support active probes",
                )
            })?;
        (None, path.to_owned(), body)
    };
    let provider_config =
        build_upstream_provider_config(provider_type, &provider.id, &channel.id, &channel.base_url);
    let headers = build_upstream_headers(
        provider_type,
        &body,
        channel.extra_headers.as_ref(),
        &channel.api_key,
        probe.upstream_model,
        probe.logical_model,
        session,
    );
    let request = upstream::json_request(
        http,
        &provider_config,
        &channel.api_key,
        &path,
        upstream::JsonBody::new(&body),
        &headers,
    )
    .map_err(|err| preparation("HTTP construction", "upstream_request_failed", &err.message))?;
    Ok(PreparedProbe {
        request,
        completion,
        provider_type,
        failure_classification_rules: settings.failure_classification_rules.clone(),
    })
}

#[derive(Default)]
struct ProbeResponse {
    failure_class: Option<RetryableFailureClass>,
    status: Option<StatusCode>,
    retry_after_seconds: Option<u16>,
}

impl ProbeResponse {
    /// Whether the model answered. An answer that a limit cut off counts, because the limit is ours.
    fn judge(
        &mut self,
        answer: Result<Response, ApiError>,
        rules: &crate::monoize_routing::failures::CompiledFailureRules,
    ) -> Result<(), ProbeFailure> {
        let error = match answer.map(|answer| answer.end) {
            Ok(end) if is_answered(&end.status) && end.error.is_none() => return Ok(()),
            Ok(end) => end.error.unwrap_or_else(|| ApiError {
                message: Some(format!(
                    "upstream response ended with status {}",
                    end.status.as_str()
                )),
                ..ApiError::default()
            }),
            Err(error) => error,
        };
        let ApiError {
            class,
            code,
            message,
            ..
        } = error;
        let signals = [message.as_deref(), code.as_deref(), class.as_deref()];
        let status = self.status.map(|status| status.as_u16());
        self.failure_class = rules.classify(status, signals);
        Err(ProbeFailure {
            code,
            error_type: class,
            message: message.unwrap_or_else(|| "upstream error".to_owned()),
        })
    }

    fn finish(self, result: Result<Option<Usage>, ProbeFailure>) -> ChannelProbeOutcome {
        let mut outcome = ChannelProbeOutcome {
            ok: result.is_ok(),
            usage: None,
            http_status: self.status.map(|status| status.as_u16()),
            retry_after_seconds: self.retry_after_seconds,
            failure_class: None,
            error_code: None,
            error_type: None,
            error: None,
        };
        match result {
            Ok(usage) => outcome.usage = usage,
            Err(failure) => {
                outcome.failure_class = self.failure_class.or_else(|| {
                    classify_channel_health_failure(
                        Some(outcome.http_status?),
                        failure.code.as_deref(),
                        failure.error_type.as_deref(),
                    )
                });
                outcome.error_code = failure.code;
                outcome.error_type = failure.error_type;
                outcome.error = Some(failure.message);
            }
        }
        outcome
    }
}

fn is_answered(status: &Status) -> bool {
    matches!(status, Status::Completed | Status::Incomplete)
}

fn format_probe_http_error(status: StatusCode, body: &str) -> String {
    let body = body.trim();
    let mut end = body.len().min(512);
    while !body.is_char_boundary(end) {
        end -= 1;
    }
    let body = &body[..end];
    let mut message = format!("upstream returned {}", status.as_u16());
    if let Some(reason) = status.canonical_reason() {
        message.push(' ');
        message.push_str(reason);
    }
    if !body.is_empty() {
        message.push_str(": ");
        message.push_str(body);
    }
    message
}

fn body_error_signals(body: &Value) -> (Option<&str>, Option<&str>) {
    let error = upstream::reported_error_object(body);
    let member = |key| {
        error
            .get(key)
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
    };
    (member("code"), member("type"))
}

fn classify_reported_probe_error(
    rules: &crate::monoize_routing::failures::CompiledFailureRules,
    status: StatusCode,
    raw: &Value,
) -> Option<RetryableFailureClass> {
    rules.classify(
        Some(status.as_u16()),
        ["message", "code", "type"].map(|key| raw.get(key).and_then(Value::as_str)),
    )
}

fn native_probe_request(provider_type: ProviderType, model: &str) -> Option<(&'static str, Value)> {
    let body = match provider_type {
        ProviderType::OpenaiImage => {
            json!({"model": model, "prompt": "test", "size": "1024x1024", "n": 1})
        }
        ProviderType::OpenrouterImage => json!({"model": model, "prompt": "test", "n": 1}),
        ProviderType::SystemOne | ProviderType::OpenrouterDecisions => json!({
            "model": model, "state": "ping", "questions": {"ping": {"type": "noul", "instructions": "Is this a ping?"}},
        }),
        ProviderType::OpenaiDecisions => json!({
            "model": model, "input": "ping", "questions": [{"type": "predicate", "name": "ping", "instructions": "Is this a ping?"}],
        }),
        _ => return None,
    };
    Some((upstream_path(provider_type), body))
}
