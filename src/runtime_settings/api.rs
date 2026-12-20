use super::*;
use crate::{
    app::AppState,
    dashboard_handlers::session_helpers::require_admin,
    error::{AppError, AppResult},
};
use axum::{
    Json,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
};
use serde_json::{Map, json};

fn invalid(message: impl Into<String>) -> AppError {
    AppError::new(
        StatusCode::BAD_REQUEST,
        "invalid_runtime_setting",
        message.into(),
    )
}
fn failure(error: String) -> AppError {
    if error == "runtime_settings_changed" {
        return AppError::new(
            StatusCode::CONFLICT,
            "runtime_settings_changed",
            "Reload the settings before saving again",
        );
    }
    tracing::error!("runtime settings database operation failed");
    AppError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "runtime_settings_failed",
        "Could not access runtime settings",
    )
}

#[derive(Deserialize)]
pub(crate) struct Target {
    node: Option<String>,
}

fn target_id(state: &AppState, node: Option<String>) -> AppResult<String> {
    let db = state.full_db();
    let id = node.unwrap_or_else(|| store::local_id(&db.db_pool, &state.runtime.listen));
    if id.is_empty()
        || id.len() > 320
        || id.trim() != id
        || id.chars().any(|c| c.is_control() || c == '/')
        || (db.db_pool.is_sqlite() && id != "local")
    {
        return Err(invalid("Invalid node identifier"));
    }
    Ok(id)
}

fn view(
    options: &Options,
    revision: Option<String>,
    node: String,
    local: String,
    nodes: Vec<String>,
    sqlite: bool,
) -> Json<Value> {
    let mut values = options.value();
    let mut configured = Vec::new();
    for &key in SECRETS {
        if values[key] != "" {
            configured.push(key);
        }
        values[key] = Value::Null;
    }
    let bounds: Map<_, _> = ranges()
        .iter()
        .map(|(key, min, max)| (key.to_string(), json!([min, max])))
        .collect();
    let effective = (node == local).then(|| options.resources());
    Json(
        json!({"effective": effective,"node":node,"local":local,"nodes":nodes,"sqlite":sqlite,"revision":revision,
        "values":values,"defaults":Options::default(),"bounds":bounds,"configured":configured,"secrets":SECRETS}),
    )
}

pub(crate) async fn get(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Target>,
) -> AppResult<Json<Value>> {
    require_admin(&headers, &state).await?;
    let db = &state.full_db().db_pool;
    let node = target_id(&state, query.node)?;
    let local = store::local_id(db, &state.runtime.listen);
    let (options, revision) = match store::read(db, &node).await.map_err(failure)? {
        Some((o, r)) => (o, Some(r)),
        None if node != local => (
            Options {
                node_role: "replica".into(),
                ..Default::default()
            },
            None,
        ),
        None => return Err(invalid("Missing node settings")),
    };
    let nodes = store::list(db).await.map_err(failure)?;
    Ok(view(&options, revision, node, local, nodes, db.is_sqlite()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Patch {
    node: String,
    revision: Option<String>,
    changes: Map<String, Value>,
}

pub(crate) async fn update(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(patch): Json<Patch>,
) -> AppResult<Json<Value>> {
    require_admin(&headers, &state).await?;
    let _guard = state.settings_update_lock.lock().await;
    let db = &state.full_db().db_pool;
    let node = target_id(&state, Some(patch.node))?;
    let local = store::local_id(db, &state.runtime.listen);
    let row = store::read(db, &node).await.map_err(failure)?;
    if row.as_ref().map(|(_, r)| r) != patch.revision.as_ref() {
        return Err(failure("runtime_settings_changed".into()));
    }
    let before = row.map(|(o, _)| o).unwrap_or_else(|| Options {
        node_role: "replica".into(),
        ..Default::default()
    });
    let explicit_token = patch.changes.contains_key("replica_token");
    let mut values = before.value();
    for (key, v) in patch.changes {
        let Some(old) = values.get_mut(&key) else {
            return Err(invalid("Unknown runtime setting"));
        };
        if v.is_null() {
            *old = Options::default().value()[&key].take();
        } else if v.is_u64() && old.is_number() {
            *old = v;
        } else if let Some(text) = v.as_str()
            && old.is_string()
        {
            *old = Value::String(text.trim().to_owned());
        } else {
            return Err(invalid(format!("Invalid type for {key}")).with_param(key));
        }
    }
    let options: Options =
        serde_json::from_value(values).map_err(|_| invalid("Invalid runtime settings"))?;
    options
        .validate(&state.runtime.database_dsn)
        .map_err(invalid)?;
    if before.primary_internal_url != options.primary_internal_url
        && !before.replica_token.is_empty()
        && !explicit_token
    {
        return Err(invalid(
            "Provide the shared token when changing the primary URL",
        ));
    }
    if before.cap_api_endpoint != options.cap_api_endpoint
        && !before.cap_secret_key.is_empty()
        && !options.cap_api_endpoint.is_empty()
        && before.cap_secret_key == options.cap_secret_key
    {
        return Err(invalid("Replace the Cap secret when changing the endpoint"));
    }
    if node == local {
        check_directories(&before, &options)
            .await
            .map_err(invalid)?;
    }
    let mut nodes = store::list(db).await.map_err(failure)?;
    if !nodes.contains(&node) {
        nodes.push(node.clone());
    }
    let revision = store::write(db, &node, &options, patch.revision.as_deref())
        .await
        .map_err(failure)?;
    if node == local {
        publish(options.clone());
    }
    Ok(view(
        &options,
        Some(revision),
        node,
        local,
        nodes,
        db.is_sqlite(),
    ))
}

// Dedicated stores may remove stale files. Never adopt a populated, unrelated directory.
pub(super) async fn check_directories(old: &Options, next: &Options) -> Result<(), String> {
    for (name, from, to) in [
        (
            "payload_spool_dir",
            &old.payload_spool_dir,
            &next.payload_spool_dir,
        ),
        (
            "request_log_spool_dir",
            &old.request_log_spool_dir,
            &next.request_log_spool_dir,
        ),
        (
            "image_transform_cache_dir",
            &old.image_transform_cache_dir,
            &next.image_transform_cache_dir,
        ),
        (
            "replica_metering_spool_dir",
            &old.replica_metering_spool_dir,
            &next.replica_metering_spool_dir,
        ),
    ] {
        if from == to || to.is_empty() {
            continue;
        }
        let path = std::path::Path::new(to);
        let err = || format!("Choose a writable directory for {name}");
        tokio::fs::create_dir_all(path).await.map_err(|_| err())?;
        if name != "payload_spool_dir"
            && tokio::fs::read_dir(path)
                .await
                .map_err(|_| err())?
                .next_entry()
                .await
                .map_err(|_| err())?
                .is_some()
        {
            return Err(format!("{name} requires an empty dedicated directory"));
        }
        tempfile::NamedTempFile::new_in(path).map_err(|_| err())?;
    }
    Ok(())
}
