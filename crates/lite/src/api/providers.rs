use super::{Control, View, api_error, console_error};
use crate::edit::ErrorCode;
use crate::{config, edit, secrets::Secrets};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post, put},
};
use monoize_core::{
    error::{AppError, AppResult},
    http_clients::HttpClients,
    monoize_routing::{
        console::*,
        probes::{
            self, FetchChannelModelsRequest, ProbeChannelWebsocketRequest, TestChannelRequest,
        },
        *,
    },
};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    sync::{Arc, atomic::Ordering},
};

pub(super) fn routes() -> Router<Control> {
    Router::new()
        .route("/providers", get(list).post(create))
        .route("/providers/{id}", get(detail).put(update).delete(remove))
        .route("/providers/reorder", post(reorder))
        .route("/providers/{id}/channels/{channel}/enabled", put(enable))
        .route("/providers/{id}/channels/{channel}/test", post(test))
        .route("/fetch-channel-models", post(fetch))
        .route("/probe-channel-websocket", post(probe))
        .route(
            "/transforms/registry",
            get(|| async {
                let mut items = builtins();
                items.sort_by(|a, b| a["type_id"].as_str().cmp(&b["type_id"].as_str()));
                Json(items)
            }),
        )
}

fn write_error(error: edit::Error) -> AppError {
    if error.code == ErrorCode::ConfigConflict {
        api_error(edit::conflict())
    } else {
        console_error(error)
    }
}

async fn list(State(c): State<Control>) -> Json<Vec<ProviderListEntry>> {
    let v = c.view();
    let mut providers: Vec<_> = v.providers.clone();
    let health = match &v.gateway {
        Some(g) => HealthSnapshot::capture(g, &providers).await,
        None => HealthSnapshot::default(),
    };
    let mut usage = c.history.usage();
    let complete = HashSet::new();
    Json(
        providers
            .drain(..)
            .map(|mut provider| {
                apply_provider_runtime(&mut provider, &health);
                let model_runtime_statuses =
                    build_provider_model_runtime_statuses(&provider, &complete, &health);
                ProviderListEntry {
                    live_usage: usage.remove(&provider.id).unwrap_or_default().window(),
                    provider,
                    model_runtime_statuses,
                    unpriced_model_count: 0,
                    unpriced_model_ids: Vec::new(),
                }
            })
            .collect(),
    )
}

async fn reply(view: Arc<View>, id: &str) -> super::DashboardResult<Json<MonoizeProvider>> {
    let mut p = view.provider(id).map_err(api_error)?.clone();
    if let Some(gateway) = &view.gateway {
        p = provider_with_runtime(gateway, p).await;
    }
    Ok(Json(p))
}

async fn detail(
    State(c): State<Control>,
    Path(id): Path<String>,
) -> super::DashboardResult<Json<MonoizeProvider>> {
    reply(c.view(), &id).await
}

fn invalid(message: String) -> AppError {
    AppError::new(StatusCode::BAD_REQUEST, "invalid_request", message)
}

fn validate_proxies(channels: &[CreateMonoizeChannelInput]) -> AppResult<()> {
    // Resolve placeholders only for the selected routes, during compilation.
    for (index, channel) in channels.iter().enumerate() {
        if channel
            .proxy_url
            .as_deref()
            .is_some_and(|url| url.contains("${"))
        {
            continue;
        }
        validate_channel_proxy_urls(std::slice::from_ref(channel))
            .map_err(|e| e.with_param(format!("channels[{index}].proxy_url")))?;
    }
    Ok(())
}

async fn create(
    State(c): State<Control>,
    Json(body): Json<CreateMonoizeProviderInput>,
) -> super::DashboardResult<(StatusCode, Json<MonoizeProvider>)> {
    validate_proxies(&body.channels)?;
    validate_channel_protocols(&body.channels)?;
    validation::validate_create_provider_input(&body).map_err(invalid)?;
    let id = uuid::Uuid::new_v4().simple().to_string();
    let key = id.clone();
    let view = c
        .save_checked(move |doc, _| edit::create(doc, &key, body))
        .await
        .map_err(write_error)?;
    Ok((StatusCode::CREATED, reply(view, &id).await?))
}

async fn update(
    State(c): State<Control>,
    Path(id): Path<String>,
    Json(body): Json<UpdateMonoizeProviderInput>,
) -> super::DashboardResult<Json<MonoizeProvider>> {
    if body.expected_updated_at.is_none()
        && body
            .channels
            .as_ref()
            .is_some_and(|v| v.is_empty() || v.iter().any(|ch| ch.id.is_some()))
    {
        return Err(api_error(edit::conflict()).into());
    }
    if let Some(channels) = &body.channels {
        validate_proxies(channels)?;
        validate_channel_protocols(channels)?;
    }
    validation::validate_update_provider_input(&body).map_err(invalid)?;
    let key = id.clone();
    let view = c
        .save_checked(move |doc, v| edit::update(doc, v, &key, body))
        .await
        .map_err(write_error)?;
    reply(view, &id).await
}

async fn enable(
    State(c): State<Control>,
    Path((id, channel)): Path<(String, String)>,
    Json(body): Json<SetChannelEnabledRequest>,
) -> super::DashboardResult<Json<MonoizeProvider>> {
    let key = id.clone();
    let view = c
        .save_checked(move |doc, v| {
            edit::enable(
                doc,
                v,
                &key,
                &channel,
                body.enabled,
                body.expected_updated_at,
            )
        })
        .await
        .map_err(write_error)?;
    reply(view, &id).await
}

async fn remove(
    State(c): State<Control>,
    Path(id): Path<String>,
) -> super::DashboardResult<Json<Value>> {
    c.save_checked(move |doc, v| {
        v.provider(&id)?;
        edit::remove_upstream(doc, &id)
    })
    .await
    .map_err(write_error)?;
    Ok(Json(json!({"success":true})))
}

async fn reorder(
    State(c): State<Control>,
    Json(input): Json<ReorderProvidersInput>,
) -> super::DashboardResult<Json<Value>> {
    let view = c
        .save_checked(move |doc, v| edit::reorder(doc, v, input))
        .await
        .map_err(write_error)?;
    let updated_at = view
        .providers
        .first()
        .map(|p| p.updated_at)
        .filter(|at| view.providers.iter().all(|p| p.updated_at == *at))
        .map(monoize_core::timestamps::rfc3339);
    Ok(Json(json!({"success":true,"updated_at":updated_at})))
}

impl View {
    fn stored(
        &self,
        p: &Option<String>,
        c: &Option<String>,
        secrets: &mut Secrets,
    ) -> AppResult<Option<(&MonoizeProvider, MonoizeChannel)>> {
        let (Some(p), Some(c)) = (p, c) else {
            return Ok(None);
        };
        let Ok(provider) = self.provider(p.trim()) else {
            return Ok(None);
        };
        let Some(mut channel) = provider
            .channels
            .iter()
            .find(|ch| ch.id == c.trim())
            .cloned()
        else {
            return Ok(None);
        };
        secrets.resolve(&mut channel).map_err(invalid)?;
        Ok(Some((provider, channel)))
    }

    fn prepare(
        &self,
        secrets: &mut Secrets,
        url: &mut String,
        proxy: &mut Option<Option<String>>,
        key: &Option<String>,
    ) -> AppResult<HttpClients> {
        if let Some(key) = key {
            secrets.add(key.trim());
        }
        *url = config::expand(std::mem::take(url), secrets).map_err(invalid)?;
        if let Some(Some(proxy)) = proxy {
            *proxy = config::expand(std::mem::take(proxy), secrets).map_err(invalid)?;
        }
        if let Some(g) = &self.gateway {
            return Ok(g.http_clients.clone());
        }
        let global = config::proxy_url(self.proxy.clone(), secrets).map_err(invalid)?;
        HttpClients::new(global.as_deref()).map_err(invalid)
    }
}

async fn test(
    State(c): State<Control>,
    Path((id, channel)): Path<(String, String)>,
    body: Option<Json<TestChannelRequest>>,
) -> super::DashboardResult<Json<Value>> {
    let view = c.view();
    let mut provider = view.provider(&id).map_err(api_error)?.clone();
    let mut secrets = Secrets::default();
    if let Some(target) = provider.channels.iter_mut().find(|ch| ch.id == channel) {
        secrets.resolve(target).map_err(invalid)?;
    }
    let gateway = view
        .gateway
        .as_ref()
        .ok_or_else(|| invalid("The gateway is not running.".into()))?;
    let revision = gateway.routing_config_revision.load(Ordering::Acquire);
    secrets
        .reply(probes::test_channel(gateway, &provider, &channel, body, revision).await)
        .map_err(Into::into)
}

async fn fetch(
    State(c): State<Control>,
    Json(mut body): Json<FetchChannelModelsRequest>,
) -> super::DashboardResult<Json<Value>> {
    let view = c.view();
    let mut secrets = Secrets::default();
    let clients = view.prepare(
        &mut secrets,
        &mut body.base_url,
        &mut body.proxy_url,
        &body.api_key,
    )?;
    let stored = view.stored(&body.provider_id, &body.channel_id, &mut secrets)?;
    secrets
        .reply(
            probes::fetch_channel_models(
                &clients,
                body,
                stored.as_ref().map(|(_, channel)| channel),
            )
            .await,
        )
        .map_err(Into::into)
}
async fn probe(
    State(c): State<Control>,
    Json(mut body): Json<ProbeChannelWebsocketRequest>,
) -> super::DashboardResult<Json<Value>> {
    let view = c.view();
    let mut secrets = Secrets::default();
    let clients = view.prepare(
        &mut secrets,
        &mut body.base_url,
        &mut body.proxy_url,
        &body.api_key,
    )?;
    let stored = view.stored(&body.provider_id, &body.channel_id, &mut secrets)?;
    secrets
        .reply(
            probes::probe_channel_websocket(
                &clients,
                view.settings.timeout(),
                body,
                stored.as_ref().map(|(p, c)| (*p, c)),
            )
            .await,
        )
        .map_err(Into::into)
}
