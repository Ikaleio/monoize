use super::{Control, View, api_error, console_error};
use crate::lite::edit;
use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post, put},
};
use monoize_control::ErrorCode;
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

fn write_error(error: monoize_control::Error) -> AppError {
    if error.code == ErrorCode::ConfigConflict {
        api_error(edit::conflict())
    } else {
        console_error(error)
    }
}

// The dialog has a single model mapping. Preserve the ordered glob list in the
// routing catalog and include those names only in the console's projection.
fn project(mut provider: MonoizeProvider) -> MonoizeProvider {
    for c in &mut provider.channels {
        c.models.extend(c.wildcard_models.drain(..));
    }
    provider
}

async fn list(State(c): State<Control>) -> Json<Vec<ProviderListEntry>> {
    let v = c.view();
    let mut providers: Vec<_> = v.providers.iter().cloned().map(project).collect();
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

async fn reply(view: Arc<View>, id: &str) -> AppResult<Json<MonoizeProvider>> {
    let mut p = project(view.provider(id).map_err(api_error)?.clone());
    if let Some(gateway) = &view.gateway {
        p = provider_with_runtime(gateway, p).await;
    }
    Ok(Json(p))
}

async fn detail(
    State(c): State<Control>,
    Path(id): Path<String>,
) -> AppResult<Json<MonoizeProvider>> {
    reply(c.view(), &id).await
}

fn invalid(message: String) -> AppError {
    AppError::new(StatusCode::BAD_REQUEST, "invalid_request", message)
}

async fn create(
    State(c): State<Control>,
    Json(body): Json<CreateMonoizeProviderInput>,
) -> AppResult<(StatusCode, Json<MonoizeProvider>)> {
    validate_channel_proxy_urls(&body.channels)?;
    validate_channel_protocols(&body.channels)?;
    validation::validate_create_provider_input(&body).map_err(invalid)?;
    let id = uuid::Uuid::new_v4().simple().to_string();
    let key = id.clone();
    let view = c
        .save(move |doc, _| edit::create(doc, &key, body))
        .await
        .map_err(write_error)?;
    Ok((StatusCode::CREATED, reply(view, &id).await?))
}

async fn update(
    State(c): State<Control>,
    Path(id): Path<String>,
    Json(body): Json<UpdateMonoizeProviderInput>,
) -> AppResult<Json<MonoizeProvider>> {
    if let Some(channels) = &body.channels {
        validate_channel_proxy_urls(channels)?;
        validate_channel_protocols(channels)?;
    }
    validation::validate_update_provider_input(&body).map_err(invalid)?;
    let key = id.clone();
    let view = c
        .save(move |doc, v| edit::update(doc, v, &key, body))
        .await
        .map_err(write_error)?;
    reply(view, &id).await
}

async fn enable(
    State(c): State<Control>,
    Path((id, channel)): Path<(String, String)>,
    Json(body): Json<SetChannelEnabledRequest>,
) -> AppResult<Json<MonoizeProvider>> {
    let key = id.clone();
    let view = c
        .save(move |doc, v| {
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

async fn remove(State(c): State<Control>, Path(id): Path<String>) -> AppResult<Json<Value>> {
    c.save(move |doc, v| {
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
) -> AppResult<Json<Value>> {
    let view = c
        .save(move |doc, v| edit::reorder(doc, v, input))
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
    ) -> Option<(&MonoizeProvider, &MonoizeChannel)> {
        let provider = self.provider(p.as_deref()?.trim()).ok()?;
        let id = c.as_deref()?.trim();
        Some((provider, provider.channels.iter().find(|ch| ch.id == id)?))
    }
    fn clients(&self) -> AppResult<HttpClients> {
        if let Some(g) = &self.gateway {
            return Ok(g.http_clients.clone());
        }
        HttpClients::new(self.proxy.as_deref()).map_err(invalid)
    }
}

async fn test(
    State(c): State<Control>,
    Path((id, channel)): Path<(String, String)>,
    body: Option<Json<TestChannelRequest>>,
) -> AppResult<Json<Value>> {
    let view = c.view();
    let provider = view.provider(&id).map_err(api_error)?;
    let gateway = view
        .gateway
        .as_ref()
        .ok_or_else(|| invalid("The gateway is not running.".into()))?;
    let revision = gateway.routing_config_revision.load(Ordering::Acquire);
    probes::test_channel(gateway, provider, &channel, body, revision).await
}

async fn fetch(
    State(c): State<Control>,
    Json(body): Json<FetchChannelModelsRequest>,
) -> AppResult<Json<Value>> {
    let view = c.view();
    let channel = view
        .stored(&body.provider_id, &body.channel_id)
        .map(|(_, c)| c);
    probes::fetch_channel_models(&view.clients()?, body, channel).await
}
async fn probe(
    State(c): State<Control>,
    Json(body): Json<ProbeChannelWebsocketRequest>,
) -> AppResult<Json<Value>> {
    let view = c.view();
    let stored = view.stored(&body.provider_id, &body.channel_id);
    probes::probe_channel_websocket(&view.clients()?, view.settings.timeout(), body, stored).await
}
