use super::{extract::Json, session_helpers::get_current_user};
use crate::{
    app::AppState,
    db::DbPool,
    entity::model_metadata_records,
    users::{User, resolve_user_permitted_groups},
};
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
};
use monoize_core::{
    error::{AppError, AppResult},
    monoize_routing::{
        ChannelModelOverride, MonoizeProviderType as ApiType, groups::canonicalize_group_ids,
    },
};
use sea_orm::{ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, QuerySelect};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

const SQL_IN_CHUNK: usize = 500;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModelKindsRequest {
    models: Vec<String>,
    channel_id: Option<String>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Chat,
    Mixed,
    Image,
    Other,
}

#[derive(Serialize)]
pub(crate) struct ModelKind {
    kind: Kind,
    image_input: Option<bool>,
}

#[derive(Default)]
struct Metadata {
    kind: Option<Kind>,
    image_input: Option<bool>,
}

fn has_image(types: &[Value]) -> bool {
    types
        .iter()
        .filter_map(Value::as_str)
        .any(|t| t == "image" || t.starts_with("image/"))
}

fn metadata(mode: Option<&str>, provider: Option<&str>, raw: &str) -> Metadata {
    let data = provider.and_then(|_| serde_json::from_str::<Value>(raw).ok());
    let modalities = data
        .as_ref()
        .zip(provider)
        .map(|(data, name)| &data["providers"][name]["modalities"]);
    let image_input = modalities
        .and_then(|m| m["input"].as_array())
        .map(|types| has_image(types));
    let output = modalities.and_then(|m| m["output"].as_array());
    let kind = match output {
        Some(types) if has_image(types) => Some(if types.iter().any(|t| t == "text") {
            Kind::Mixed
        } else {
            Kind::Image
        }),
        _ => match mode.map(str::trim) {
            None | Some("") => None,
            Some("chat") => Some(Kind::Chat),
            Some("image") => Some(Kind::Image),
            Some(_) => Some(Kind::Other),
        },
    };
    Metadata { kind, image_input }
}

#[derive(Default)]
struct Routes {
    image_only: Option<bool>,
    redirects: Vec<String>,
}

impl Routes {
    fn classify(&self, name: &str, records: &HashMap<String, Metadata>) -> ModelKind {
        let mut facts = std::iter::once(name)
            .chain(self.redirects.iter().map(String::as_str))
            .filter_map(|key| records.get(key));
        let image_input = facts.clone().find_map(|row| row.image_input);
        let kind = if self.image_only == Some(true) {
            Kind::Image
        } else {
            facts.find_map(|row| row.kind).unwrap_or(Kind::Chat)
        };
        ModelKind { kind, image_input }
    }
}

fn internal(error: impl std::fmt::Display) -> AppError {
    tracing::error!(%error, "failed to classify Playground models");
    AppError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "internal_error",
        "model information is unavailable",
    )
}

enum RouteScope {
    Pinned(String),
    ActiveAll,
    ActiveScoped {
        groups: HashSet<String>,
        allowed_models: HashSet<String>,
    },
}

async fn route_scope(
    state: &AppState,
    user: &User,
    channel_id: Option<String>,
) -> AppResult<RouteScope> {
    if let Some(id) = channel_id {
        return Ok(RouteScope::Pinned(id));
    }
    if user.role.can_manage_users() {
        return Ok(RouteScope::ActiveAll);
    }
    let store = &state.full_db().user_store;
    let plan_access = store
        .get_active_billing_plan_access(&user.id)
        .await
        .map_err(internal)?;
    let (plan_groups, plan_models) = match plan_access {
        Some((groups, models)) => (Some(groups), models),
        None => (None, Vec::new()),
    };
    let all_groups = store.routing_groups().await.map_err(internal)?;
    let permitted = resolve_user_permitted_groups(user, &all_groups, plan_groups.as_deref());
    Ok(RouteScope::ActiveScoped {
        groups: permitted.into_iter().map(|group| group.id).collect(),
        allowed_models: plan_models.into_iter().collect(),
    })
}

fn provider_allowed(raw: Option<String>, permitted: &HashSet<String>) -> AppResult<bool> {
    let Some(raw) = raw else {
        return Ok(false);
    };
    if raw.trim().is_empty() {
        return Ok(false);
    }
    let ids = serde_json::from_str::<Vec<String>>(&raw).map_err(internal)?;
    Ok(canonicalize_group_ids(&ids)
        .iter()
        .any(|id| permitted.contains(id)))
}

async fn load_route_chunk(
    db: &DbPool,
    chunk: &[String],
    scope: &RouteScope,
    models: &mut HashMap<String, Routes>,
) -> AppResult<()> {
    let placeholders = (1..=chunk.len())
        .map(|i| format!("${i}"))
        .collect::<Vec<_>>()
        .join(",");
    let mut values: Vec<sea_orm::Value> = chunk.iter().map(|n| n.as_str().into()).collect();
    let extra = match scope {
        RouteScope::Pinned(id) => {
            values.push(id.as_str().into());
            format!("AND c.id = ${}", values.len())
        }
        RouteScope::ActiveAll | RouteScope::ActiveScoped { .. } => {
            "AND p.enabled = 1 AND c.enabled = 1 AND c.weight > 0".to_owned()
        }
    };
    let permitted_groups = match scope {
        RouteScope::ActiveScoped { groups, .. } => Some(groups),
        RouteScope::Pinned(_) | RouteScope::ActiveAll => None,
    };
    // Pinned lookups include disabled routes; normal traffic sees only active routes.
    // Neither upstream credentials nor endpoint URLs are selected.
    let sql = format!(
        "SELECT c.id, c.provider_type, c.model_overrides_json, p.group_ids,
                cm.model_name, cm.redirect
         FROM monoize_channel_models cm JOIN monoize_channels c ON c.id = cm.channel_id
         JOIN monoize_providers p ON p.id = c.provider_id
         WHERE cm.model_name IN ({placeholders}) {extra}
         ORDER BY p.priority, p.created_at, p.id, c.channel_position, c.id"
    );
    let rows = db
        .read()
        .query_all_raw(db.stmt(&sql, values))
        .await
        .map_err(internal)?;
    let mut last = None;
    let mut allowed = true;
    let mut rules: Vec<ChannelModelOverride> = Vec::new();
    for row in rows {
        let channel_id: String = row.try_get("", "id").map_err(internal)?;
        if last.as_ref() != Some(&channel_id) {
            allowed = match permitted_groups {
                Some(groups) => {
                    provider_allowed(row.try_get("", "group_ids").map_err(internal)?, groups)?
                }
                None => true,
            };
            if allowed {
                let raw: String = row.try_get("", "model_overrides_json").map_err(internal)?;
                rules = serde_json::from_str(&raw).map_err(internal)?;
            }
            last = Some(channel_id);
        }
        if !allowed {
            continue;
        }
        let name: String = row.try_get("", "model_name").map_err(internal)?;
        let default: String = row.try_get("", "provider_type").map_err(internal)?;
        let api = ChannelModelOverride::effective_api_type(&rules, &name)
            .map(|rule| rule.0)
            .or_else(|| ApiType::from_str(&default));
        let image = matches!(api, Some(ApiType::OpenaiImage | ApiType::Replicate));
        let model = models
            .get_mut(&name)
            .expect("query is restricted to requested names");
        model.image_only = Some(model.image_only.unwrap_or(true) && image);
        let target: Option<String> = row.try_get("", "redirect").map_err(internal)?;
        if let Some(id) = target.as_deref().map(str::trim).filter(|s| !s.is_empty())
            && !model.redirects.iter().any(|existing| existing == id)
        {
            model.redirects.push(id.to_owned());
        }
    }
    Ok(())
}

async fn routes(
    db: &DbPool,
    requested: Vec<String>,
    scope: RouteScope,
) -> AppResult<HashMap<String, Routes>> {
    let mut models: HashMap<_, _> = requested
        .into_iter()
        .map(|id| (id, Routes::default()))
        .collect();
    if matches!(&scope, RouteScope::ActiveScoped { groups, .. } if groups.is_empty()) {
        return Ok(models);
    }
    let query_names: Vec<String> = match &scope {
        RouteScope::ActiveScoped { allowed_models, .. } if !allowed_models.is_empty() => models
            .keys()
            .filter(|name| allowed_models.contains(name.as_str()))
            .cloned()
            .collect(),
        _ => models.keys().cloned().collect(),
    };
    for chunk in query_names.chunks(SQL_IN_CHUNK) {
        load_route_chunk(db, chunk, &scope, &mut models).await?;
    }
    Ok(models)
}

async fn load_metadata(db: &DbPool, ids: Vec<&str>) -> AppResult<HashMap<String, Metadata>> {
    use model_metadata_records::{Column, Entity};
    let mut records = HashMap::with_capacity(ids.len());
    for chunk in ids.chunks(SQL_IN_CHUNK) {
        let rows = Entity::find()
            .select_only()
            .columns([
                Column::ModelId,
                Column::Mode,
                Column::ModelsDevProvider,
                Column::RawJson,
            ])
            .filter(Column::ModelId.is_in(chunk.iter().copied()))
            .into_tuple::<(String, Option<String>, Option<String>, String)>()
            .all(db.read())
            .await
            .map_err(internal)?;
        for (id, mode, provider, raw) in rows {
            records.insert(id, metadata(mode.as_deref(), provider.as_deref(), &raw));
        }
    }
    Ok(records)
}

pub(crate) async fn model_kinds(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<ModelKindsRequest>,
) -> AppResult<Json<HashMap<String, ModelKind>>> {
    let user = get_current_user(&headers, &state).await?;
    if input.channel_id.is_some() && !user.role.can_manage_users() {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "playground_channel_forbidden",
            "admin session required",
        ));
    }
    let channel_id = match input.channel_id {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err(AppError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "channel_id must not be empty",
                )
                .with_param("channel_id"));
            }
            Some(trimmed.to_owned())
        }
        None => None,
    };
    if input.models.len() > 2000 {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "models must contain at most 2000 names",
        )
        .with_param("models"));
    }
    if input.models.is_empty() {
        return Ok(Json(HashMap::new()));
    }
    let db = &state.full_db().db_pool;
    let scope = route_scope(&state, &user, channel_id).await?;
    let sources = routes(db, input.models, scope).await?;
    let ids: Vec<&str> = sources
        .iter()
        .flat_map(|(model, routes)| {
            std::iter::once(model.as_str()).chain(routes.redirects.iter().map(String::as_str))
        })
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let records = load_metadata(db, ids).await?;
    Ok(Json(
        sources
            .into_iter()
            .map(|(id, routes)| {
                let profile = routes.classify(&id, &records);
                (id, profile)
            })
            .collect(),
    ))
}
