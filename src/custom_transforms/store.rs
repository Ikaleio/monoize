//! Persistence and runtime snapshot for custom JS transforms
//! (`custom-js-transforms.spec.md` §4–§6).

use super::SandboxLimits;
use super::frontmatter::{
    CUSTOM_TRANSFORM_ID_PREFIX, CustomTransformVisibility, at_line, parse_frontmatter,
};
use crate::db::DbPool;
use crate::transforms::script;
use crate::transforms::{Phase, TransformScope};
use jiff::Timestamp;
use sea_orm::{ConnectionTrait, TransactionTrait};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, RwLock};

pub fn source_max_bytes() -> usize {
    crate::runtime_settings::current().custom_js_source_max_bytes
}

/// CJS-VAL-4 registry default when no `configSchema` is declared.
pub fn default_config_schema() -> Value {
    json!({"type": "object", "properties": {}})
}

/// One compiled snapshot entry for an enabled custom transform (CJS-RT-1).
pub struct CustomTransformEntry {
    pub id: String,
    pub name: String,
    pub description: String,
    pub author: String,
    pub source: Arc<str>,
    pub visibility: CustomTransformVisibility,
    pub phases: Vec<Phase>,
    pub scopes: Vec<TransformScope>,
    pub config_schema: Option<Value>,
}

/// Point-in-time map of every enabled custom transform, atomically replaced
/// after each successful mutation.
#[derive(Default)]
pub struct CustomTransformSnapshot {
    entries: HashMap<String, Arc<CustomTransformEntry>>,
}

impl CustomTransformSnapshot {
    pub fn from_entries(entries: HashMap<String, Arc<CustomTransformEntry>>) -> Self {
        Self { entries }
    }

    pub fn get(&self, id: &str) -> Option<&Arc<CustomTransformEntry>> {
        self.entries.get(id)
    }

    pub fn values(&self) -> impl Iterator<Item = &Arc<CustomTransformEntry>> {
        self.entries.values()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Shared, atomically swappable snapshot pointer. The default handle holds an
/// empty snapshot, which resolves no custom transform.
#[derive(Clone, Default)]
pub struct CustomTransformSnapshotHandle {
    inner: Arc<RwLock<Arc<CustomTransformSnapshot>>>,
    revision: Arc<std::sync::atomic::AtomicU64>,
}

impl CustomTransformSnapshotHandle {
    pub fn get(&self) -> Arc<CustomTransformSnapshot> {
        self.inner
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision.load(std::sync::atomic::Ordering::Acquire)
    }

    fn set(&self, next: Arc<CustomTransformSnapshot>) {
        let mut snapshot = self
            .inner
            .write()
            .unwrap_or_else(|error| error.into_inner());
        *snapshot = next;
        self.revision
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }
}

/// Full stored row in API shape (CJS-API-1). `config_schema` always carries a
/// concrete object (stored schema or the CJS-VAL-4 default).
#[derive(Debug, Clone, Serialize)]
pub struct CustomTransformRecord {
    pub id: String,
    pub name: String,
    pub description: String,
    pub author: String,
    pub source: String,
    pub enabled: bool,
    pub visibility: CustomTransformVisibility,
    pub phases: Vec<Phase>,
    pub scopes: Vec<TransformScope>,
    pub config_schema: Value,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug)]
pub enum CustomTransformError {
    /// HTTP 400 `invalid_custom_transform`.
    Invalid(String),
    /// HTTP 409 `custom_transform_exists`.
    Exists,
    /// HTTP 404.
    NotFound,
    /// HTTP 500.
    Internal(String),
}

impl CustomTransformError {
    fn internal(error: impl ToString) -> Self {
        Self::Internal(error.to_string())
    }
}

#[derive(Clone, Default)]
pub struct CustomTransformStore {
    db: Option<DbPool>,
    publication: Arc<tokio::sync::Mutex<()>>,
    snapshot: CustomTransformSnapshotHandle,
}

const SELECT_COLUMNS: &str = "id, name, description, author, source, enabled, visibility, \
                              phases, scopes, config_schema, created_at, updated_at";

impl CustomTransformStore {
    pub async fn new(db: DbPool) -> Result<Self, String> {
        let store = Self {
            db: Some(db),
            ..Self::default()
        };
        store.reload().await?;
        Ok(store)
    }

    pub fn in_memory() -> Self {
        Self::default()
    }

    fn db(&self) -> Result<&DbPool, String> {
        self.db
            .as_ref()
            .ok_or_else(|| "custom transform store is read-only in memory mode".into())
    }

    /// The shared handle for read-side consumers (API-key validation).
    pub fn snapshot_handle(&self) -> CustomTransformSnapshotHandle {
        self.snapshot.clone()
    }

    /// Point-in-time snapshot of enabled custom transforms.
    pub fn snapshot(&self) -> Arc<CustomTransformSnapshot> {
        self.snapshot.get()
    }

    /// CJS-RT-1/CJS-RT-7: rebuilds the snapshot from the enabled rows.
    pub async fn reload(&self) -> Result<(), String> {
        let Some(db) = &self.db else {
            return Ok(());
        };
        let _publication = self.publication.lock().await;
        self.snapshot.set(Self::load_snapshot(db, db.read()).await?);
        Ok(())
    }

    async fn load_snapshot(
        db: &DbPool,
        conn: &impl ConnectionTrait,
    ) -> Result<Arc<CustomTransformSnapshot>, String> {
        let rows = conn
            .query_all_raw(db.stmt(
                &format!(
                    "SELECT {SELECT_COLUMNS} FROM custom_transforms WHERE enabled = $1 ORDER BY id ASC"
                ),
                vec![sea_orm::Value::from(true)],
            ))
            .await
            .map_err(|e| e.to_string())?;

        let mut entries = HashMap::with_capacity(rows.len());
        for row in &rows {
            let record = row_to_record(row)?;
            entries.insert(
                record.id.clone(),
                Arc::new(CustomTransformEntry {
                    id: record.id,
                    name: record.name,
                    description: record.description,
                    author: record.author,
                    source: record.source.into(),
                    visibility: record.visibility,
                    phases: record.phases,
                    scopes: record.scopes,
                    config_schema: Some(record.config_schema),
                }),
            );
        }
        Ok(Arc::new(CustomTransformSnapshot { entries }))
    }

    /// CJS-API-1 listing: every row including disabled ones, ordered by id.
    pub async fn list(&self) -> Result<Vec<CustomTransformRecord>, String> {
        let Some(db) = &self.db else {
            return Ok(Vec::new());
        };
        let rows = db
            .read()
            .query_all_raw(db.stmt(
                &format!("SELECT {SELECT_COLUMNS} FROM custom_transforms ORDER BY id ASC"),
                vec![],
            ))
            .await
            .map_err(|e| e.to_string())?;
        rows.iter().map(row_to_record).collect()
    }

    pub async fn get(&self, id: &str) -> Result<Option<CustomTransformRecord>, String> {
        let Some(db) = &self.db else {
            return Ok(None);
        };
        let row = db
            .read()
            .query_one_raw(db.stmt(
                &format!("SELECT {SELECT_COLUMNS} FROM custom_transforms WHERE id = $1"),
                vec![id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;
        row.as_ref().map(row_to_record).transpose()
    }

    /// CJS-API-2 create: §3 validation, insert, epoch bump, snapshot reload.
    pub async fn create(
        &self,
        source: String,
        enabled: bool,
    ) -> Result<CustomTransformRecord, CustomTransformError> {
        let db = self.db().map_err(CustomTransformError::Internal)?;
        let validated = validate_source_for_save(&source, None).await?;
        let now = crate::timestamps::rfc3339(Timestamp::now());

        let _publication = self.publication.lock().await;
        let write_guard = db.write().await;
        let txn = write_guard
            .begin()
            .await
            .map_err(CustomTransformError::internal)?;
        let insert = txn
            .execute_raw(db.stmt(
                "INSERT INTO custom_transforms
                 (id, name, description, author, source, enabled, visibility, phases, scopes,
                  config_schema, created_at, updated_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
                vec![
                    validated.meta.id.clone().into(),
                    validated.meta.name.clone().into(),
                    validated.meta.description.clone().into(),
                    validated.meta.author.clone().into(),
                    source.clone().into(),
                    sea_orm::Value::from(enabled),
                    validated.meta.visibility.as_str().into(),
                    validated.phases_json.clone().into(),
                    validated.scopes_json.clone().into(),
                    validated.schema_json.clone().into(),
                    now.clone().into(),
                    now.into(),
                ],
            ))
            .await;
        if let Err(error) = insert {
            let message = error.to_string();
            if message.contains("UNIQUE")
                || message.contains("unique")
                || message.contains("duplicate")
            {
                return Err(CustomTransformError::Exists);
            }
            return Err(CustomTransformError::Internal(message));
        }
        crate::settings::bump_config_epoch_in_tx(db, &txn)
            .await
            .map_err(CustomTransformError::Internal)?;
        let next = Self::load_snapshot(db, &txn)
            .await
            .map_err(CustomTransformError::Internal)?;
        txn.commit().await.map_err(CustomTransformError::internal)?;
        self.snapshot.set(next);
        drop(write_guard);
        self.get(&validated.meta.id)
            .await
            .map_err(CustomTransformError::Internal)?
            .ok_or_else(|| {
                CustomTransformError::Internal("custom transform missing after create".to_string())
            })
    }

    /// CJS-API-3 update: optional source re-validation (CJS-VAL-5) and/or
    /// enabled toggle, epoch bump, snapshot reload.
    pub async fn update(
        &self,
        id: &str,
        source: Option<String>,
        enabled: Option<bool>,
    ) -> Result<CustomTransformRecord, CustomTransformError> {
        if source.is_none() && enabled.is_none() {
            return Err(CustomTransformError::Invalid(
                "at least one of 'source' or 'enabled' must be present".to_string(),
            ));
        }
        let validated = match &source {
            Some(source) => Some(validate_source_for_save(source, Some(id)).await?),
            None => None,
        };
        let now = crate::timestamps::rfc3339(Timestamp::now());

        let mut set_clauses = Vec::new();
        let mut values: Vec<sea_orm::Value> = Vec::new();
        let mut idx = 1u32;
        if let (Some(source), Some(validated)) = (&source, &validated) {
            for (column, value) in [
                ("name", sea_orm::Value::from(validated.meta.name.clone())),
                (
                    "description",
                    sea_orm::Value::from(validated.meta.description.clone()),
                ),
                (
                    "author",
                    sea_orm::Value::from(validated.meta.author.clone()),
                ),
                ("source", sea_orm::Value::from(source.clone())),
                (
                    "visibility",
                    sea_orm::Value::from(validated.meta.visibility.as_str()),
                ),
                (
                    "phases",
                    sea_orm::Value::from(validated.phases_json.clone()),
                ),
                (
                    "scopes",
                    sea_orm::Value::from(validated.scopes_json.clone()),
                ),
                (
                    "config_schema",
                    sea_orm::Value::from(validated.schema_json.clone()),
                ),
            ] {
                set_clauses.push(format!("{column} = ${idx}"));
                values.push(value);
                idx += 1;
            }
        }
        if let Some(enabled) = enabled {
            set_clauses.push(format!("enabled = ${idx}"));
            values.push(sea_orm::Value::from(enabled));
            idx += 1;
        }
        set_clauses.push(format!("updated_at = ${idx}"));
        values.push(now.into());
        idx += 1;
        values.push(id.to_string().into());

        let sql = format!(
            "UPDATE custom_transforms SET {} WHERE id = ${idx}",
            set_clauses.join(", ")
        );
        self.mutate_and_publish(&sql, values).await?;
        self.get(id)
            .await
            .map_err(CustomTransformError::Internal)?
            .ok_or_else(|| {
                CustomTransformError::Internal("custom transform missing after update".to_string())
            })
    }

    async fn mutate_and_publish(
        &self,
        sql: &str,
        values: Vec<sea_orm::Value>,
    ) -> Result<(), CustomTransformError> {
        let db = self.db().map_err(CustomTransformError::Internal)?;
        let _publication = self.publication.lock().await;
        let write_guard = db.write().await;
        let txn = write_guard
            .begin()
            .await
            .map_err(CustomTransformError::internal)?;
        let result = txn
            .execute_raw(db.stmt(sql, values))
            .await
            .map_err(CustomTransformError::internal)?;
        if result.rows_affected() == 0 {
            txn.rollback()
                .await
                .map_err(CustomTransformError::internal)?;
            return Err(CustomTransformError::NotFound);
        }
        crate::settings::bump_config_epoch_in_tx(db, &txn)
            .await
            .map_err(CustomTransformError::Internal)?;
        let next = Self::load_snapshot(db, &txn)
            .await
            .map_err(CustomTransformError::Internal)?;
        txn.commit().await.map_err(CustomTransformError::internal)?;
        self.snapshot.set(next);
        Ok(())
    }

    /// CJS-API-4 delete: row removal, epoch bump, snapshot reload. Chains
    /// referencing the id are left untouched (they become no-ops per CJS-RT-3).
    pub async fn delete(&self, id: &str) -> Result<(), CustomTransformError> {
        self.mutate_and_publish(
            "DELETE FROM custom_transforms WHERE id = $1",
            vec![id.into()],
        )
        .await
    }

    /// CJS-API-6: every Provider, global, and API-key chain that references a
    /// `js:` id, keyed by that id. `global_chain` is the global chain's rule ids.
    pub async fn references(
        &self,
        global_chain: &[String],
    ) -> Result<BTreeMap<String, Vec<CustomTransformReference>>, String> {
        let mut references: BTreeMap<String, Vec<CustomTransformReference>> = BTreeMap::new();

        let db = self.db()?;
        let provider_rows = db
            .read()
            .query_all_raw(db.stmt(
                "SELECT id, name, transforms FROM monoize_providers ORDER BY name ASC, id ASC",
                vec![],
            ))
            .await
            .map_err(|e| e.to_string())?;
        for row in &provider_rows {
            let Some(ids) = row_referenced_custom_ids(row) else {
                continue;
            };
            let id: String = row.try_get("", "id").map_err(|e| e.to_string())?;
            let name: String = row.try_get("", "name").map_err(|e| e.to_string())?;
            for transform_id in ids {
                references
                    .entry(transform_id)
                    .or_default()
                    .push(CustomTransformReference {
                        kind: "provider",
                        id: id.clone(),
                        name: name.clone(),
                        owner_user_id: None,
                        owner_username: None,
                    });
            }
        }

        let global_ids: BTreeSet<&str> = global_chain
            .iter()
            .map(String::as_str)
            .filter(|id| id.starts_with(CUSTOM_TRANSFORM_ID_PREFIX))
            .collect();
        for transform_id in global_ids {
            references
                .entry(transform_id.to_string())
                .or_default()
                .push(CustomTransformReference {
                    kind: "global",
                    id: "global_transforms".to_string(),
                    name: "global_transforms".to_string(),
                    owner_user_id: None,
                    owner_username: None,
                });
        }

        let key_rows = db
            .read()
            .query_all_raw(db.stmt(
                "SELECT a.id, a.name, a.user_id, a.transforms, u.username \
                 FROM api_keys a JOIN users u ON u.id = a.user_id \
                 ORDER BY u.username ASC, a.name ASC, a.id ASC",
                vec![],
            ))
            .await
            .map_err(|e| e.to_string())?;
        for row in &key_rows {
            let Some(ids) = row_referenced_custom_ids(row) else {
                continue;
            };
            let id: String = row.try_get("", "id").map_err(|e| e.to_string())?;
            let name: String = row.try_get("", "name").map_err(|e| e.to_string())?;
            let user_id: String = row.try_get("", "user_id").map_err(|e| e.to_string())?;
            let username: String = row.try_get("", "username").map_err(|e| e.to_string())?;
            for transform_id in ids {
                references
                    .entry(transform_id)
                    .or_default()
                    .push(CustomTransformReference {
                        kind: "api_key",
                        id: id.clone(),
                        name: name.clone(),
                        owner_user_id: Some(user_id.clone()),
                        owner_username: Some(username.clone()),
                    });
            }
        }

        Ok(references)
    }
}

/// One chain owner that references a custom transform (CJS-API-6).
#[derive(Debug, Clone, Serialize)]
pub struct CustomTransformReference {
    pub kind: &'static str,
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_user_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_username: Option<String>,
}

#[derive(Deserialize)]
struct PersistedRuleId {
    transform: String,
}

/// Distinct `js:` ids in a row's persisted `transforms` chain; `None` when the
/// column is missing or is not a rule array.
fn row_referenced_custom_ids(row: &sea_orm::QueryResult) -> Option<BTreeSet<String>> {
    let raw: String = row.try_get("", "transforms").ok()?;
    let rules: Vec<PersistedRuleId> = serde_json::from_str(&raw).ok()?;
    let ids: BTreeSet<String> = rules
        .into_iter()
        .map(|rule| rule.transform)
        .filter(|id| id.starts_with(CUSTOM_TRANSFORM_ID_PREFIX))
        .collect();
    (!ids.is_empty()).then_some(ids)
}

struct ValidatedSource {
    meta: super::frontmatter::CustomTransformMeta,
    phases_json: String,
    scopes_json: String,
    schema_json: Option<String>,
}

/// Checks a script before it is saved: its size, its frontmatter, that it runs, and on an update
/// that it still has the id of the path. The hooks of the script tell its phases.
async fn validate_source_for_save(
    source: &str,
    expected_id: Option<&str>,
) -> Result<ValidatedSource, CustomTransformError> {
    let max_bytes = source_max_bytes();
    if source.len() > max_bytes {
        return Err(CustomTransformError::Invalid(format!(
            "source exceeds {max_bytes} bytes"
        )));
    }
    let meta = parse_frontmatter(source).map_err(CustomTransformError::Invalid)?;
    if let Some(expected_id) = expected_id
        && meta.id != expected_id
    {
        return Err(CustomTransformError::Invalid(at_line(
            meta.id_line,
            format!(
                "frontmatter id '{}' must equal the path id '{expected_id}'; \
                     renaming requires delete plus create",
                meta.id
            ),
        )));
    }
    let checked = source.to_owned();
    let about =
        tokio::task::spawn_blocking(move || script::check(&checked, SandboxLimits::current()))
            .await
            .map_err(CustomTransformError::internal)?
            .map_err(CustomTransformError::Invalid)?;
    let phases: Vec<Phase> = [Phase::Request, Phase::Response]
        .into_iter()
        .filter(|phase| about.covers(*phase))
        .collect();
    if phases.is_empty() {
        return Err(CustomTransformError::Invalid(
            "the script has no hook, so it would never run".to_owned(),
        ));
    }

    let phases_json = serde_json::to_string(&phases).map_err(CustomTransformError::internal)?;
    let scopes_json =
        serde_json::to_string(&meta.scopes).map_err(CustomTransformError::internal)?;
    let schema_json = about
        .config_schema
        .map(|schema| serde_json::to_string(&schema))
        .transpose()
        .map_err(CustomTransformError::internal)?;

    Ok(ValidatedSource {
        meta,
        phases_json,
        scopes_json,
        schema_json,
    })
}

fn decode_enabled(row: &sea_orm::QueryResult) -> Result<bool, String> {
    // CJS-DB-1 stores BOOLEAN. PostgreSQL returns bool; SQLite BOOLEAN is INTEGER 0/1.
    if let Ok(value) = row.try_get::<bool>("", "enabled") {
        return Ok(value);
    }
    match row.try_get::<i32>("", "enabled") {
        Ok(0) => Ok(false),
        Ok(1) => Ok(true),
        Ok(value) => Err(format!(
            "invalid persisted enabled: expected boolean or 0/1, got {value}"
        )),
        Err(error) => Err(format!("invalid persisted enabled: {error}")),
    }
}

fn row_to_record(row: &sea_orm::QueryResult) -> Result<CustomTransformRecord, String> {
    let enabled = decode_enabled(row)?;
    let visibility_raw: String = row.try_get("", "visibility").map_err(|e| e.to_string())?;
    let visibility = CustomTransformVisibility::parse(&visibility_raw)
        .ok_or_else(|| format!("invalid persisted visibility: {visibility_raw:?}"))?;
    let phases_json: String = row.try_get("", "phases").map_err(|e| e.to_string())?;
    let phases: Vec<Phase> = serde_json::from_str(&phases_json)
        .map_err(|error| format!("invalid persisted phases: {error}"))?;
    let scopes_json: String = row.try_get("", "scopes").map_err(|e| e.to_string())?;
    let scopes: Vec<TransformScope> = serde_json::from_str(&scopes_json)
        .map_err(|error| format!("invalid persisted scopes: {error}"))?;
    let schema_raw: Option<String> = row
        .try_get("", "config_schema")
        .map_err(|e| e.to_string())?;
    let config_schema = match schema_raw {
        None => default_config_schema(),
        Some(raw) => serde_json::from_str(&raw)
            .map_err(|error| format!("invalid persisted config_schema: {error}"))?,
    };

    Ok(CustomTransformRecord {
        id: row.try_get("", "id").map_err(|e| e.to_string())?,
        name: row.try_get("", "name").map_err(|e| e.to_string())?,
        description: row.try_get("", "description").map_err(|e| e.to_string())?,
        author: row.try_get("", "author").map_err(|e| e.to_string())?,
        source: row.try_get("", "source").map_err(|e| e.to_string())?,
        enabled,
        visibility,
        phases,
        scopes,
        config_schema,
        created_at: row.try_get("", "created_at").map_err(|e| e.to_string())?,
        updated_at: row.try_get("", "updated_at").map_err(|e| e.to_string())?,
    })
}
