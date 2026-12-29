use super::runtime::record_channel_test_health;
use crate::app::AppState;
use crate::dashboard_handlers::session_helpers::require_admin;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use futures_util::FutureExt;
use monoize_core::egress::{Egress, IpVersion};
use monoize_core::error::{AppError, AppResult};
use monoize_core::handlers::channel_probe::prepare_channel_probe;
use monoize_core::monoize_routing::{
    ChannelProbe, MonoizeChannel, MonoizeProvider, MonoizeProviderType,
    deserialize_nullable_override, select_channel_probe_model,
};
use monoize_core::upstream_websocket::ResponsesWsSession;
use serde::Deserialize;
use serde_json::{Value, json};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::time::timeout;

fn discovery_body_error(error: monoize_core::bounded_response::BoundedResponseError) -> AppError {
    let code = if error.is_limit_exceeded() {
        "upstream_discovery_response_too_large"
    } else {
        "upstream_fetch_failed"
    };
    AppError::new(
        StatusCode::BAD_GATEWAY,
        code,
        monoize_core::error::error_chain(&error),
    )
}

async fn parse_discovery_json_response(response: reqwest::Response) -> AppResult<Value> {
    let status = response.status();
    let body = monoize_core::bounded_response::read_upstream_discovery_body(response)
        .await
        .map_err(discovery_body_error)?;
    if !status.is_success() {
        return Err(AppError::new(
            StatusCode::BAD_GATEWAY,
            "upstream_fetch_failed",
            format!(
                "upstream returned {status}: {}",
                String::from_utf8_lossy(&body)
            ),
        ));
    }

    serde_json::from_slice(&body).map_err(|error| {
        AppError::new(
            StatusCode::BAD_GATEWAY,
            "upstream_fetch_failed",
            format!("failed to parse response: {error}"),
        )
    })
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FetchChannelModelsRequest {
    pub provider_type: monoize_core::monoize_routing::MonoizeProviderType,
    pub base_url: String,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub provider_id: Option<String>,
    #[serde(default)]
    pub channel_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_nullable_override")]
    pub proxy_url: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_nullable_override")]
    pub ip_version: Option<Option<IpVersion>>,
}

fn resolve_discovery_egress(
    proxy_url: &Option<Option<String>>,
    ip_version: Option<Option<IpVersion>>,
    stored_channel: Option<&MonoizeChannel>,
) -> AppResult<Egress> {
    let stored = stored_channel
        .map(MonoizeChannel::egress)
        .unwrap_or_default();
    let ip = ip_version.unwrap_or(stored.ip);
    let Some(proxy_url) = proxy_url else {
        return Ok(Egress { ip, ..stored });
    };
    let egress = Egress::new(proxy_url.as_deref(), ip);
    if let Some(url) = &egress.proxy {
        monoize_core::http_clients::parse_channel_proxy_url(url).map_err(|detail| {
            AppError::new(StatusCode::BAD_REQUEST, "invalid_request", detail)
                .with_param("proxy_url")
        })?;
    }
    Ok(egress)
}

fn resolve_fetch_channel_api_key<'a>(
    api_key: Option<&'a str>,
    stored_channel: Option<&'a MonoizeChannel>,
    has_channel_ids: bool,
) -> AppResult<&'a str> {
    if let Some(api_key) = api_key.map(str::trim).filter(|value| !value.is_empty()) {
        return Ok(api_key);
    }

    if !has_channel_ids {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_input",
            "api_key is required for unsaved channels",
        ));
    }
    let channel = stored_channel.ok_or_else(|| {
        AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_input",
            "stored channel key could not be resolved",
        )
    })?;

    let api_key = channel.api_key.trim();
    if api_key.is_empty() {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_input",
            "api_key is required for unsaved channels",
        ));
    }

    Ok(api_key)
}

pub async fn fetch_channel_models(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<FetchChannelModelsRequest>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;

    let base_url = body.base_url.trim();
    if base_url.is_empty() {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_input",
            "base_url is required",
        ));
    }
    let stored =
        resolve_stored_provider_channel(&state, &body.provider_id, &body.channel_id).await?;
    let stored_channel = stored.as_ref().map(|(_, channel)| channel);
    let api_key = resolve_fetch_channel_api_key(
        body.api_key.as_deref(),
        stored_channel,
        has_channel_ids(&body.provider_id, &body.channel_id),
    )?;
    let egress = resolve_discovery_egress(&body.proxy_url, body.ip_version, stored_channel)?;
    let client = state
        .gateway
        .http_clients
        .for_channel(&egress)
        .map_err(|detail| {
            AppError::new(StatusCode::BAD_GATEWAY, "upstream_fetch_failed", detail)
        })?;

    let url = match body.provider_type {
        monoize_core::monoize_routing::MonoizeProviderType::OpenrouterImage => {
            monoize_core::upstream::join_url(base_url, "/v1/images/models")
        }
        monoize_core::monoize_routing::MonoizeProviderType::Gemini => {
            build_gemini_models_list_url(base_url)
        }
        _ => monoize_core::upstream::join_url(base_url, "/v1/models"),
    };

    let mut request = client.get(&url).timeout(std::time::Duration::from_secs(15));
    request =
        monoize_core::monoize_routing::apply_provider_api_key(request, body.provider_type, api_key);
    if body.provider_type == monoize_core::monoize_routing::MonoizeProviderType::Messages {
        request = request.header("anthropic-version", "2023-06-01");
    }

    let resp_body = if body.provider_type == MonoizeProviderType::Gemini {
        match monoize_core::gemini_models::fetch(request, Duration::from_secs(15)).await? {
            monoize_core::gemini_models::Catalog::Complete(_, value) => value,
            monoize_core::gemini_models::Catalog::Upstream(resp) => {
                parse_discovery_json_response(resp).await?
            }
        }
    } else {
        let resp = request.send().await.map_err(|e| {
            AppError::new(
                StatusCode::BAD_GATEWAY,
                "upstream_fetch_failed",
                format!(
                    "failed to fetch models: {}",
                    monoize_core::error::error_chain(&e)
                ),
            )
        })?;

        parse_discovery_json_response(resp).await?
    };

    let models: Vec<String> = extract_model_ids(body.provider_type, &resp_body);
    Ok(Json(json!({ "models": models })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProbeChannelWebsocketRequest {
    pub provider_type: monoize_core::monoize_routing::MonoizeProviderType,
    pub base_url: String,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub provider_id: Option<String>,
    #[serde(default)]
    pub channel_id: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default, deserialize_with = "deserialize_nullable_override")]
    pub proxy_url: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_nullable_override")]
    pub ip_version: Option<Option<IpVersion>>,
}

pub async fn probe_channel_websocket(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<ProbeChannelWebsocketRequest>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    let stored =
        resolve_stored_provider_channel(&state, &body.provider_id, &body.channel_id).await?;
    let stored_provider = stored.as_ref().map(|(provider, _)| provider);
    let stored_channel = stored.as_ref().map(|(_, channel)| channel);
    let api_key = resolve_fetch_channel_api_key(
        body.api_key.as_deref(),
        stored_channel,
        has_channel_ids(&body.provider_id, &body.channel_id),
    )?;
    let egress = resolve_discovery_egress(&body.proxy_url, body.ip_version, stored_channel)?
        .or_proxy(state.gateway.http_clients.global_proxy_url().as_deref());
    if body.provider_type == MonoizeProviderType::Urp {
        let (headers, _) = monoize_core::handlers::routing::resolve_static_ws_extra_headers(
            stored_channel.and_then(|ch| ch.extra_headers.as_ref()),
            api_key,
        );
        let result = monoize_core::upstream_websocket::native::probe(
            body.base_url.trim(),
            &headers,
            egress,
            15_000,
        )
        .await;
        return Ok(Json(match result {
            Ok(()) => json!({"supported":true, "http_status":101, "warmup":"skipped"}),
            Err(error) => {
                json!({"supported":false,"http_status":error.http_status,"error":error.message,"warmup":"skipped"})
            }
        }));
    }
    if body.provider_type != monoize_core::monoize_routing::MonoizeProviderType::Responses {
        return Ok(Json(json!({
            "supported": false,
            "http_status": serde_json::Value::Null,
            "warmup": "skipped",
            "error": "provider_type is not responses"
        })));
    }
    let request_timeout_ms = {
        let runtime = state.gateway.monoize_runtime.read().await;
        stored_provider
            .and_then(|provider| provider.request_timeout_ms_override)
            .unwrap_or(runtime.request_timeout_ms)
            .max(1)
    };
    let ws_headers = websocket_probe_headers(
        api_key,
        stored_channel,
        body.base_url.trim(),
        body.model.as_deref(),
    );
    let started = std::time::Instant::now();
    let remaining_ms = || {
        request_timeout_ms
            .saturating_sub(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX))
            .max(1)
    };
    match AssertUnwindSafe(
        monoize_core::upstream_websocket::connect_responses_websocket(
            body.base_url.trim(),
            &ws_headers,
            &egress,
            remaining_ms(),
        ),
    )
    .catch_unwind()
    .await
    {
        Err(_) => Ok(Json(json!({
            "supported": false,
            "http_status": serde_json::Value::Null,
            "warmup": "skipped",
            "error": "upstream WebSocket TLS initialization failed"
        }))),
        Ok(Err(err)) => Ok(Json(json!({
            "supported": false,
            "http_status": err.http_status,
            "warmup": "skipped",
            "error": err.message
        }))),
        Ok(Ok(mut session)) => {
            let model = body.model.as_deref().map(str::trim);
            let warmup = match model.filter(|model| !model.is_empty()) {
                Some(model) => warm_up(&mut session, model, remaining_ms()).await,
                None => "skipped",
            };
            session.close().await;
            Ok(Json(json!({
                "supported": true,
                "http_status": 101,
                "warmup": warmup,
                "error": serde_json::Value::Null
            })))
        }
    }
}

async fn warm_up(
    session: &mut Box<dyn ResponsesWsSession>,
    model: &str,
    timeout_ms: u64,
) -> &'static str {
    let payload = json!({
        "type": "response.create",
        "model": model,
        "generate": false
    });
    let answered = timeout(Duration::from_millis(timeout_ms), async {
        session.send_text(payload.to_string()).await?;
        session.next_text().await
    })
    .await;
    match answered {
        Ok(Ok(Some(_))) => "ok",
        _ => "protocol_error",
    }
}

fn has_channel_ids(provider_id: &Option<String>, channel_id: &Option<String>) -> bool {
    [provider_id, channel_id]
        .into_iter()
        .all(|id| id.as_deref().is_some_and(|value| !value.trim().is_empty()))
}

async fn resolve_stored_provider_channel(
    state: &AppState,
    provider_id: &Option<String>,
    channel_id: &Option<String>,
) -> AppResult<Option<(MonoizeProvider, MonoizeChannel)>> {
    let provider_id = provider_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let channel_id = channel_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let (Some(provider_id), Some(channel_id)) = (provider_id, channel_id) else {
        return Ok(None);
    };
    let provider = state
        .monoize_store
        .get_provider(provider_id)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?;
    let Some(provider) = provider else {
        return Ok(None);
    };
    let Some(index) = provider
        .channels
        .iter()
        .position(|channel| channel.id == channel_id)
    else {
        return Ok(None);
    };
    let channel = provider.channels[index].clone();
    Ok(Some((provider, channel)))
}

#[derive(Debug, Deserialize)]
pub struct TestChannelRequest {
    pub model: Option<String>,
    pub stream: Option<bool>,
}

pub async fn test_channel(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((provider_id, channel_id)): Path<(String, String)>,
    body: Option<Json<TestChannelRequest>>,
) -> AppResult<impl IntoResponse> {
    require_admin(&headers, &state).await?;
    let routing_config_revision = state
        .gateway
        .routing_config_revision
        .load(Ordering::Acquire);

    let provider = state
        .monoize_store
        .get_provider(&provider_id)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?
        .ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "not_found", "provider not found"))?;

    let channel = provider
        .channels
        .iter()
        .find(|c| c.id == channel_id)
        .ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "not_found", "channel not found"))?;

    let (requested_model, requested_stream) = body
        .map(|Json(body)| (body.model, body.stream))
        .unwrap_or_default();

    let (probe, initial_stream, request_timeout_ms, settings) = {
        let runtime = state.gateway.monoize_runtime.read().await;
        let probe = resolve_test_model(
            &provider,
            channel,
            requested_model.as_deref(),
            runtime.active_probe_model.as_deref(),
            requested_stream,
        )?;
        let stream = probe.is_completion()
            && requested_stream.unwrap_or_else(|| runtime.probe_stream(&provider, channel));
        (
            probe,
            stream,
            runtime.request_timeout(&provider),
            runtime.clone(),
        )
    };

    let started_at = std::time::Instant::now();
    // PX6: the connectivity test leaves this node the way requests of the channel do.
    let test_http = state
        .gateway
        .http_clients
        .for_channel(&channel.egress())
        .map_err(|detail| {
            AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                format!("channel proxy_url cannot be used: {detail}"),
            )
        })?;
    let (stream, outcome) = match prepare_channel_probe(
        &state.gateway,
        &test_http,
        &provider,
        channel,
        probe,
        &settings,
        initial_stream,
    )
    .await
    {
        Ok(prepared) => (
            prepared.is_stream(),
            prepared.send(request_timeout_ms).await,
        ),
        Err(error) => (initial_stream, error.into_outcome()),
    };
    tracing::debug!(channel_id = %channel.id, provider = %provider.name, probe_model = %probe.logical_model, success = outcome.ok, "channel test probe result");
    let latency_ms = started_at.elapsed().as_millis() as u64;

    record_channel_test_health(
        &state,
        &provider,
        channel,
        probe.logical_model,
        routing_config_revision,
        &outcome,
    )
    .await;

    Ok(Json(json!({
        "success": outcome.ok,
        "latency_ms": latency_ms,
        "model": probe.logical_model,
        "stream": stream,
        "http_status": outcome.http_status,
        "error_code": outcome.error_code,
        "error_type": outcome.error_type,
        "error": outcome.error,
    })))
}

fn build_gemini_models_list_url(base_url: &str) -> String {
    let base = base_url.trim_end_matches('/');
    if base.ends_with("/v1beta") || base.ends_with("/v1") {
        format!("{base}/models")
    } else {
        format!("{base}/v1beta/models")
    }
}

fn extract_model_ids(
    provider_type: monoize_core::monoize_routing::MonoizeProviderType,
    body: &Value,
) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut models: Vec<String> = match provider_type {
        monoize_core::monoize_routing::MonoizeProviderType::Gemini => body
            .get("models")
            .and_then(|d| d.as_array())
            .into_iter()
            .flatten()
            .filter_map(|item| {
                item.get("name")
                    .and_then(|id| id.as_str())
                    .map(|value| value.strip_prefix("models/").unwrap_or(value).to_string())
            })
            .filter(|id| seen.insert(id.clone()))
            .collect(),
        // DR-C3: TypeSafe lists models as `models[].name`; other System One
        // hosts use the OpenAI `data[].id` list.
        monoize_core::monoize_routing::MonoizeProviderType::SystemOne => {
            let from_data = string_field_ids(body.get("data"), "id", &mut seen);
            if from_data.is_empty() {
                string_field_ids(body.get("models"), "name", &mut seen)
            } else {
                from_data
            }
        }
        _ => string_field_ids(body.get("data"), "id", &mut seen),
    };
    models.sort();
    models
}

fn string_field_ids(
    items: Option<&Value>,
    field: &str,
    seen: &mut std::collections::HashSet<String>,
) -> Vec<String> {
    items
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| item.get(field).and_then(Value::as_str).map(String::from))
        .filter(|id| seen.insert(id.clone()))
        .collect()
}

fn websocket_probe_headers(
    api_key: &str,
    stored_channel: Option<&MonoizeChannel>,
    base_url: &str,
    model: Option<&str>,
) -> Vec<(String, String)> {
    let probe_model = model.map(str::trim).filter(|m| !m.is_empty()).unwrap_or("");
    let is_codex = match stored_channel {
        Some(channel) => {
            if !probe_model.is_empty() {
                channel.effective_api_type(probe_model).2.dialect
                    == monoize_core::monoize_routing::ResponsesDialect::Codex
            } else {
                channel.responses.is_some_and(|r| {
                    r.dialect == monoize_core::monoize_routing::ResponsesDialect::Codex
                }) || channel.models.keys().any(|m| {
                    channel.effective_api_type(m).2.dialect
                        == monoize_core::monoize_routing::ResponsesDialect::Codex
                })
            }
        }
        None => base_url
            .trim_end_matches('/')
            .ends_with("/backend-api/codex"),
    };
    let (extras, session) = match stored_channel {
        Some(channel) => {
            let affinity_enabled = channel.session_affinity_auto.unwrap_or_else(|| {
                monoize_core::monoize_routing::default_session_affinity_auto(&channel.base_url)
            });
            (
                channel.extra_headers.as_ref(),
                affinity_enabled.then_some("mono-ws-probe"),
            )
        }
        None => (None, None),
    };
    monoize_core::handlers::routing::resolve_probe_ws_headers(
        extras,
        api_key,
        probe_model,
        probe_model,
        session,
        is_codex,
    )
}

fn resolve_test_model<'a>(
    provider: &MonoizeProvider,
    channel: &'a MonoizeChannel,
    requested_model: Option<&'a str>,
    global_probe_model: Option<&str>,
    requested_stream: Option<bool>,
) -> AppResult<ChannelProbe<'a>> {
    let model = requested_model
        .or_else(|| select_channel_probe_model(provider, channel, global_probe_model))
        .ok_or_else(|| {
            AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "no model available for testing; specify a model or add models to this provider",
            )
        })?;
    let probe = ChannelProbe::for_model(channel, model).ok_or_else(|| {
        AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "model is not supported by this channel",
        )
    })?;
    if probe.provider_type == MonoizeProviderType::Replicate {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "replicate channels do not support completion probe tests",
        ));
    }
    if requested_stream == Some(true) && !probe.is_completion() {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "this channel API type does not support streaming liveness tests",
        ));
    }

    Ok(probe)
}
