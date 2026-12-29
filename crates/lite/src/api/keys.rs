use super::{Control, DashboardResult as AppResult, Revision, View, console_error};
use crate::edit::{self, keys};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    routing::{get, post},
};
use monoize_core::api_keys::{
    ApiKeyCreatedResponse, ApiKeyResponse, BatchDeleteApiKeysRequest, CreateApiKeyRequest,
    UpdateApiKeyRequest,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;
use toml_edit::DocumentMut;

pub(super) fn routes() -> Router<Control> {
    Router::new()
        .route("/tokens", get(list).post(create))
        .route("/tokens/{id}", get(detail).put(update).delete(remove))
        .route("/tokens/batch-delete", post(batch_delete))
        .route("/tokens/access", get(access).put(set_access))
}

async fn save(
    c: Control,
    revision: Revision,
    change: impl FnOnce(&mut DocumentMut, &View) -> Result<edit::Expected, edit::Error> + Send + 'static,
) -> AppResult<Arc<View>> {
    let before = c.view();
    c.save_checked(move |doc, view| {
        revision.check(view)?;
        change(doc, view)
    })
    .await
    .map_err(|mut error| {
        before.secrets.redact(&mut error.message, None);
        console_error(error).into()
    })
}

async fn list(State(c): State<Control>) -> Json<Vec<ApiKeyResponse>> {
    Json(
        c.view()
            .keys
            .rows
            .iter()
            .map(|key| key.response())
            .collect(),
    )
}

fn reply(view: &View, id: &str) -> AppResult<Json<ApiKeyResponse>> {
    view.keys
        .find(id)
        .map(|key| Json(key.response()))
        .ok_or_else(|| console_error(keys::missing_key()).into())
}

async fn detail(
    State(c): State<Control>,
    Path(id): Path<String>,
) -> AppResult<Json<ApiKeyResponse>> {
    reply(&c.view(), &id)
}

async fn create(
    State(c): State<Control>,
    Query(revision): Query<Revision>,
    Json(body): Json<CreateApiKeyRequest>,
) -> AppResult<(StatusCode, Json<ApiKeyCreatedResponse>)> {
    body.validate_expiry()?;
    let view = save(c, revision, move |doc, v| {
        keys::create(doc, v, keys::requested(body)?)
    })
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(view.keys.rows.last().unwrap().created()),
    ))
}

async fn update(
    State(c): State<Control>,
    Path(id): Path<String>,
    Query(revision): Query<Revision>,
    Json(body): Json<UpdateApiKeyRequest>,
) -> AppResult<Json<ApiKeyResponse>> {
    let key = id.clone();
    let view = save(c, revision, move |doc, v| keys::update(doc, v, &key, body)).await?;
    reply(&view, &id)
}

async fn remove(
    State(c): State<Control>,
    Path(id): Path<String>,
    Query(revision): Query<Revision>,
) -> AppResult<Json<Value>> {
    save(c, revision, move |doc, v| {
        v.keys.find(&id).ok_or_else(keys::missing_key)?;
        keys::remove(doc, v, &[id])
    })
    .await?;
    Ok(Json(json!({"success":true})))
}

async fn batch_delete(
    State(c): State<Control>,
    Query(revision): Query<Revision>,
    Json(body): Json<BatchDeleteApiKeysRequest>,
) -> AppResult<Json<Value>> {
    body.validate()?;
    let previous = c.view();
    revision.check(&previous).map_err(console_error)?;
    let before = previous.keys.rows.len();
    let view = save(c, revision, move |doc, v| keys::remove(doc, v, &body.ids)).await?;
    Ok(Json(
        json!({"success":true,"deleted_count":before - view.keys.rows.len()}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetAccess {
    require_key: bool,
}

#[derive(Serialize)]
struct Access {
    require_key: bool,
    revision: String,
}

fn access_reply(view: &View) -> Json<Access> {
    Json(Access {
        require_key: view.keys.required(),
        revision: view.service.revision.clone(),
    })
}

async fn access(State(c): State<Control>) -> Json<Access> {
    access_reply(&c.view())
}

async fn set_access(
    State(c): State<Control>,
    Query(revision): Query<Revision>,
    Json(body): Json<SetAccess>,
) -> AppResult<Json<Access>> {
    let view = save(c, revision, move |doc, v| {
        keys::access(doc, v, body.require_key)
    })
    .await?;
    Ok(access_reply(&view))
}
