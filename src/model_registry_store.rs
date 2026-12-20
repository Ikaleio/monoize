mod models_dev;
use crate::db::DbPool;
use crate::model_capability_store::ModelCapabilityStore;
use crate::urp::ProviderProtocol;
use jiff::Timestamp;
pub use models_dev::normalize_model_id;
pub(crate) use models_dev::{group_models_dev_variants, official_variant};
use sea_orm::{ConnectionTrait, TransactionTrait};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(sea_orm::FromQueryResult)]
pub(crate) struct ModelTokenLimits {
    model_id: String,
    pub max_input_tokens: Option<i64>,
    pub max_output_tokens: Option<i64>,
    pub max_tokens: Option<i64>,
}

/// Metadata rows no longer carry prices (`model-pricing.spec.md` MP-Y10);
/// prices live only in `model_prices`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DbModelMetadataRecord {
    pub model_id: String,
    pub models_dev_provider: Option<String>,
    pub mode: Option<String>,
    pub max_input_tokens: Option<i64>,
    pub max_output_tokens: Option<i64>,
    pub max_tokens: Option<i64>,
    pub raw_json: Value,
    pub source: String,
    pub updated_at: Timestamp,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpsertModelMetadataInput {
    pub source: Option<String>,
    #[serde(default, deserialize_with = "deserialize_nullable_field")]
    pub models_dev_provider: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_nullable_field")]
    pub mode: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_nullable_field")]
    pub max_input_tokens: Option<Option<i64>>,
    #[serde(default, deserialize_with = "deserialize_nullable_field")]
    pub max_output_tokens: Option<Option<i64>>,
    #[serde(default, deserialize_with = "deserialize_nullable_field")]
    pub max_tokens: Option<Option<i64>>,
}

fn deserialize_nullable_field<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelMetadataSyncResult {
    pub success: bool,
    pub upserted: usize,
    pub skipped: usize,
    pub deleted: u64,
    pub fetched_at: String,
}

#[derive(Clone)]
pub struct ModelRegistryStore {
    backend: Backend,
}

#[derive(Clone)]
enum Backend {
    Db(DbPool),
    Memory(Arc<ModelCapabilityStore>),
}

impl ModelRegistryStore {
    pub async fn new(db: DbPool) -> Result<Self, String> {
        Ok(Self {
            backend: Backend::Db(db),
        })
    }

    pub fn in_memory(capabilities: Arc<ModelCapabilityStore>) -> Self {
        Self {
            backend: Backend::Memory(capabilities),
        }
    }

    fn db(&self) -> Result<&DbPool, String> {
        match &self.backend {
            Backend::Db(db) => Ok(db),
            Backend::Memory(_) => Err("model metadata requires a database".into()),
        }
    }

    /// Loads only the token limits for a visible page of logical models.
    pub(crate) async fn model_token_limits<'a>(
        &self,
        mut ids: impl ExactSizeIterator<Item = &'a str>,
    ) -> Result<HashMap<String, ModelTokenLimits>, String> {
        use crate::entity::model_metadata_records::{Column, Entity};
        use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QuerySelect};

        let mut limits = HashMap::new();
        let db = match &self.backend {
            Backend::Db(db) => db,
            Backend::Memory(capabilities) => {
                let catalog = capabilities.catalog().await?;
                for id in ids {
                    let resolved = catalog.resolve(ProviderProtocol::Responses, None, id, None);
                    if let Some(limit) = resolved.capabilities.default_max_tokens {
                        let max_output_tokens = Some(i64::try_from(limit).unwrap_or(i64::MAX));
                        let row = ModelTokenLimits {
                            model_id: id.to_owned(),
                            max_input_tokens: None,
                            max_output_tokens,
                            max_tokens: None,
                        };
                        limits.insert(row.model_id.clone(), row);
                    }
                }
                return Ok(limits);
            }
        };
        while ids.len() > 0 {
            let rows = Entity::find()
                .select_only()
                .columns([
                    Column::ModelId,
                    Column::MaxInputTokens,
                    Column::MaxOutputTokens,
                    Column::MaxTokens,
                ])
                .filter(Column::ModelId.is_in(ids.by_ref().take(500)))
                .into_model::<ModelTokenLimits>()
                .all(db.read())
                .await
                .map_err(|e| e.to_string())?;
            for row in rows {
                limits.insert(row.model_id.clone(), row);
            }
        }
        Ok(limits)
    }

    pub async fn list_model_metadata(&self) -> Result<Vec<DbModelMetadataRecord>, String> {
        let db = self.db()?;
        let rows = db
            .read()
            .query_all_raw(db.stmt(
                "SELECT model_id, models_dev_provider, mode, max_input_tokens,
                        max_output_tokens, max_tokens, raw_json, source, updated_at
                 FROM model_metadata_records
                 ORDER BY model_id ASC",
                vec![],
            ))
            .await
            .map_err(|e| e.to_string())?;

        rows.iter().map(row_to_model_metadata).collect()
    }

    pub async fn list_marketplace_model_metadata(
        &self,
    ) -> Result<Vec<DbModelMetadataRecord>, String> {
        let db = self.db()?;
        let rows = db
            .read()
            .query_all_raw(db.stmt(
                "SELECT DISTINCT
                        m.model_id, m.models_dev_provider, m.mode, m.max_input_tokens,
                        m.max_output_tokens, m.max_tokens, m.raw_json, m.source, m.updated_at
                 FROM model_metadata_records AS m
                 INNER JOIN monoize_channel_models AS cm ON cm.model_name = m.model_id
                 INNER JOIN monoize_channels AS c ON c.id = cm.channel_id
                 INNER JOIN monoize_providers AS p ON p.id = c.provider_id
                 WHERE p.enabled = 1
                   AND c.enabled = 1
                   AND c.weight > 0
                 ORDER BY m.model_id ASC",
                vec![],
            ))
            .await
            .map_err(|e| e.to_string())?;

        rows.iter().map(row_to_model_metadata).collect()
    }

    pub async fn get_model_metadata(
        &self,
        model_id: &str,
    ) -> Result<Option<DbModelMetadataRecord>, String> {
        let db = self.db()?;
        let row = db
            .read()
            .query_one_raw(db.stmt(
                "SELECT model_id, models_dev_provider, mode, max_input_tokens,
                        max_output_tokens, max_tokens, raw_json, source, updated_at
                 FROM model_metadata_records
                 WHERE model_id = $1",
                vec![model_id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;

        match row {
            Some(r) => Ok(Some(row_to_model_metadata(&r)?)),
            None => Ok(None),
        }
    }

    pub async fn upsert_model_metadata(
        &self,
        model_id: &str,
        input: UpsertModelMetadataInput,
    ) -> Result<DbModelMetadataRecord, String> {
        let now = crate::timestamps::rfc3339(Timestamp::now());
        let source = input.source.as_deref().unwrap_or("manual");
        if !matches!(source, "manual" | "models_dev") {
            return Err("source must be manual or models_dev".to_string());
        }
        let db = self.db()?;
        let write_guard = db.write().await;
        let txn = write_guard.begin().await.map_err(|e| e.to_string())?;
        if db.is_postgres() {
            txn.execute_unprepared("LOCK TABLE model_metadata_records IN SHARE ROW EXCLUSIVE MODE")
                .await
                .map_err(|e| e.to_string())?;
        }
        let existing = get_model_metadata_with(db, &txn, model_id).await?;

        let models_dev_provider = merge_nullable(
            input.models_dev_provider,
            existing
                .as_ref()
                .and_then(|record| record.models_dev_provider.clone()),
        );
        let mode = merge_nullable(
            input.mode,
            existing.as_ref().and_then(|record| record.mode.clone()),
        );
        let max_input_tokens = merge_nullable(
            input.max_input_tokens,
            existing.as_ref().and_then(|record| record.max_input_tokens),
        );
        let max_output_tokens = merge_nullable(
            input.max_output_tokens,
            existing
                .as_ref()
                .and_then(|record| record.max_output_tokens),
        );
        let max_tokens = merge_nullable(
            input.max_tokens,
            existing.as_ref().and_then(|record| record.max_tokens),
        );

        txn.execute_raw(db.stmt(
            "INSERT INTO model_metadata_records
                 (model_id, models_dev_provider, mode,
                  max_input_tokens, max_output_tokens, max_tokens, raw_json, source, updated_at)
                 VALUES ($1, $2, $3, $4, $5, $6, '{}', $7, $8)
                 ON CONFLICT(model_id) DO UPDATE SET
                   models_dev_provider = excluded.models_dev_provider,
                   mode = excluded.mode,
                   max_input_tokens = excluded.max_input_tokens,
                   max_output_tokens = excluded.max_output_tokens,
                   max_tokens = excluded.max_tokens,
                   source = excluded.source,
                   updated_at = excluded.updated_at",
            vec![
                model_id.into(),
                models_dev_provider.into(),
                mode.into(),
                max_input_tokens.into(),
                max_output_tokens.into(),
                max_tokens.into(),
                source.into(),
                now.into(),
            ],
        ))
        .await
        .map_err(|e| e.to_string())?;

        let record = get_model_metadata_with(db, &txn, model_id)
            .await?
            .ok_or_else(|| "upsert succeeded but record not found".to_string())?;
        txn.commit().await.map_err(|e| e.to_string())?;
        Ok(record)
    }

    pub async fn delete_model_metadata(&self, model_id: &str) -> Result<bool, String> {
        let db = self.db()?;
        let write_guard = db.write().await;
        let result = write_guard
            .execute_raw(db.stmt(
                "DELETE FROM model_metadata_records WHERE model_id = $1",
                vec![model_id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;
        Ok(result.rows_affected() > 0)
    }
}

fn row_to_model_metadata(row: &sea_orm::QueryResult) -> Result<DbModelMetadataRecord, String> {
    let updated_at_str: String = row.try_get("", "updated_at").map_err(|e| e.to_string())?;
    let updated_at = crate::timestamps::parse(&updated_at_str).map_err(|e| e.to_string())?;
    let raw_json_str: String = row.try_get("", "raw_json").map_err(|e| e.to_string())?;
    let raw_json: Value = serde_json::from_str(&raw_json_str).map_err(|e| e.to_string())?;

    Ok(DbModelMetadataRecord {
        model_id: row.try_get("", "model_id").map_err(|e| e.to_string())?,
        models_dev_provider: row
            .try_get("", "models_dev_provider")
            .map_err(|e| e.to_string())?,
        mode: row.try_get("", "mode").map_err(|e| e.to_string())?,
        max_input_tokens: row
            .try_get("", "max_input_tokens")
            .map_err(|e| e.to_string())?,
        max_output_tokens: row
            .try_get("", "max_output_tokens")
            .map_err(|e| e.to_string())?,
        max_tokens: row.try_get("", "max_tokens").map_err(|e| e.to_string())?,
        raw_json,
        source: row.try_get("", "source").map_err(|e| e.to_string())?,
        updated_at,
    })
}

async fn get_model_metadata_with<C: ConnectionTrait>(
    db: &DbPool,
    conn: &C,
    model_id: &str,
) -> Result<Option<DbModelMetadataRecord>, String> {
    let lock_suffix = if db.is_postgres() { " FOR UPDATE" } else { "" };
    let row = conn
        .query_one_raw(db.stmt(
            &format!(
                "SELECT model_id, models_dev_provider, mode, max_input_tokens,
                    max_output_tokens, max_tokens, raw_json, source, updated_at
             FROM model_metadata_records
             WHERE model_id = $1{lock_suffix}"
            ),
            vec![model_id.into()],
        ))
        .await
        .map_err(|e| e.to_string())?;
    row.as_ref().map(row_to_model_metadata).transpose()
}

fn merge_nullable<T>(update: Option<Option<T>>, existing: Option<T>) -> Option<T> {
    update.unwrap_or(existing)
}
