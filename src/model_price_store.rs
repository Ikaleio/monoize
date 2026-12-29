//! The prices of models, and the runs that fetch the official ones.

mod pricing_keys;
pub use pricing_keys::{PriceSnapshot, PricingKeys};
mod sync;

use crate::db::DbPool;
use crate::db_cache::{EvictionClock, LoadStripes, request_path_ttl};
use crate::price_sheet;
use dashmap::DashMap;
use jiff::Timestamp;
use sea_orm::{ConnectionTrait, QueryResult, Value as SeaValue};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

/// The source whose prices come from the makers of the models.
pub const FIRST_PARTY: &str = "models_dev";

/// The prices of one model. Only a sync writes the official sheet, and only an operator the custom
/// one, so neither can overwrite the other.
#[derive(Debug, Clone, Serialize)]
pub struct ModelPriceRecord {
    pub model_id: String,
    /// See [`price_sheet`].
    pub official: Option<Value>,
    /// Where the official sheet came from.
    pub source: Option<String>,
    /// The entry of the source behind the official sheet.
    pub origin: Value,
    /// The source no longer lists the model. Its last sheet stays for review and charges nobody.
    pub retired: bool,
    /// Replaces the official sheet as a whole.
    pub custom: Option<Value>,
    /// The official sheet at the time when the custom one was saved.
    pub basis: Option<Value>,
    pub enabled: bool,
    pub updated_at: Timestamp,
}

impl ModelPriceRecord {
    /// The sheet that charges.
    pub fn sheet(&self) -> Option<&Value> {
        let official = self.official.as_ref().filter(|_| !self.retired);
        self.custom.as_ref().or(official)
    }

    /// Whether the sheet that charges is complete by itself. The maker of a model lists every fee,
    /// so a fee that such a sheet lacks does not exist.
    pub fn is_first_party(&self) -> bool {
        self.custom.is_none() && self.is_known_to_maker()
    }

    fn is_known_to_maker(&self) -> bool {
        self.source.as_deref() == Some(FIRST_PARTY)
    }

    /// Any other row counts as missing.
    pub fn is_applicable(&self) -> bool {
        self.enabled
            && self.sheet().is_some_and(|sheet| {
                price_sheet::validate(sheet).is_ok()
                    && price_sheet::calendar_available(sheet, Timestamp::now())
            })
    }

    fn bind_values(&self) -> [SeaValue; 9] {
        let text = |sheet: &Option<Value>| sheet.as_ref().map(Value::to_string);
        [
            self.model_id.clone().into(),
            text(&self.official).into(),
            self.source.clone().into(),
            self.origin.to_string().into(),
            i32::from(self.retired).into(),
            text(&self.custom).into(),
            text(&self.basis).into(),
            i32::from(self.enabled).into(),
            crate::timestamps::rfc3339(self.updated_at).into(),
        ]
    }
}

/// What an operator changes. An omitted member stays as it is.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveModelPrice {
    /// `null` goes back to the official sheet.
    #[serde(default, deserialize_with = "present")]
    pub custom: Option<Option<Value>>,
    pub enabled: Option<bool>,
}

fn present<'de, D>(deserializer: D) -> Result<Option<Option<Value>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Some(Option::<Value>::deserialize(deserializer)?))
}

/// One `price_sync_runs` row (MP-D7).
#[derive(Debug, Clone, Serialize)]
pub struct PriceSyncRun {
    pub id: String,
    pub source: String,
    pub status: String,
    pub started_at: Timestamp,
    pub finished_at: Option<Timestamp>,
    pub inserted: i32,
    pub updated: i32,
    pub skipped: i32,
    pub deleted: i32,
    pub error: Option<String>,
    pub detail_json: Value,
}

fn parse_time(raw: &str, column: &str) -> Result<Timestamp, String> {
    crate::timestamps::parse(raw).map_err(|error| format!("invalid {column} RFC3339: {error}"))
}

const COLUMNS: &str =
    "model_id, official, source, origin, retired, custom, basis, enabled, updated_at";

fn row_to_record(row: &QueryResult) -> Result<ModelPriceRecord, String> {
    let model_id: String = row.try_get("", "model_id").map_err(|e| e.to_string())?;
    let sheet = |column: &str| -> Result<Option<Value>, String> {
        let raw: Option<String> = row.try_get("", column).map_err(|e| e.to_string())?;
        raw.map(|raw| {
            serde_json::from_str(&raw)
                .map_err(|error| format!("price_sheets[{model_id}] invalid {column}: {error}"))
        })
        .transpose()
    };
    let flag = |column: &str| -> Result<bool, String> {
        let raw: i32 = row.try_get("", column).map_err(|e| e.to_string())?;
        Ok(raw != 0)
    };
    let updated_at: String = row.try_get("", "updated_at").map_err(|e| e.to_string())?;
    Ok(ModelPriceRecord {
        official: sheet("official")?,
        source: row.try_get("", "source").map_err(|e| e.to_string())?,
        origin: sheet("origin")?.unwrap_or_default(),
        retired: flag("retired")?,
        custom: sheet("custom")?,
        basis: sheet("basis")?,
        enabled: flag("enabled")?,
        updated_at: parse_time(&updated_at, "updated_at")?,
        model_id,
    })
}

/// DPT-RC5: the applicable row for one pricing key, or its absence.
struct CachedModelPrice {
    record: Option<Arc<ModelPriceRecord>>,
    loaded_at: Instant,
    generation: u64,
}

const MODEL_PRICE_CACHE_MAX_ENTRIES: usize = 4096;

#[derive(Default)]
struct ModelPriceCache {
    fill: LoadStripes,
    clock: std::sync::Mutex<EvictionClock>,
    ttl: std::time::Duration,
    entries: DashMap<String, CachedModelPrice>,
    generation: AtomicU64,
}

impl ModelPriceCache {
    fn servable(&self, entry: &CachedModelPrice) -> bool {
        entry.generation == self.generation.load(Ordering::Acquire)
            && entry.loaded_at.elapsed() <= self.ttl
    }

    fn publish(
        &self,
        model_id: String,
        record: Option<Arc<ModelPriceRecord>>,
        loaded_at: Instant,
        generation: u64,
    ) {
        let mut clock = self.clock.lock().unwrap_or_else(|e| e.into_inner());
        if self.generation.load(Ordering::Acquire) != generation {
            return;
        }
        if let Some(victim) = clock.admit(&model_id, MODEL_PRICE_CACHE_MAX_ENTRIES) {
            self.entries.remove(&victim);
        }
        self.entries.insert(
            model_id,
            CachedModelPrice {
                record,
                loaded_at,
                generation,
            },
        );
    }

    fn invalidate(&self) {
        let mut clock = self.clock.lock().unwrap_or_else(|e| e.into_inner());
        *clock = EvictionClock::default();
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.entries.clear();
    }
}

#[derive(Clone)]
pub struct ModelPriceStore {
    db: DbPool,
    price_cache: Arc<ModelPriceCache>,
}

impl ModelPriceRecord {
    fn save(&mut self, input: SaveModelPrice) -> Result<(), String> {
        match input.custom {
            Some(Some(sheet)) => {
                price_sheet::validate_input(&sheet)?;
                self.custom = Some(sheet);
                self.basis.clone_from(&self.official);
            }
            Some(None) => {
                if self.official.is_none() {
                    return Err("this model has no official price to go back to".into());
                }
                self.custom = None;
                self.basis = None;
            }
            None if self.custom.is_none() && self.official.is_none() => {
                return Err("a new price needs `custom`".into());
            }
            None => {}
        }
        if let Some(enabled) = input.enabled {
            self.enabled = enabled;
        }
        self.updated_at = Timestamp::now();
        Ok(())
    }
}

impl ModelPriceStore {
    pub fn new(db: DbPool) -> Self {
        Self {
            db,
            price_cache: Arc::new(ModelPriceCache {
                ttl: request_path_ttl(
                    monoize_core::runtime_settings::current().node_role == "replica",
                ),
                ..Default::default()
            }),
        }
    }

    /// DPT-RC5: applicable rows (MP-R2/MP-R4) for the given pricing keys.
    /// Keys without a servable cache entry are read with one set-based
    /// `list_by_model_ids` call.
    pub async fn list_applicable_by_model_ids(
        &self,
        model_ids: &[String],
    ) -> Result<HashMap<String, Arc<ModelPriceRecord>>, String> {
        let cache = &self.price_cache;
        let mut loading = None;
        loop {
            let generation = cache.generation.load(Ordering::Acquire);
            let mut applicable = HashMap::with_capacity(model_ids.len());
            let mut missing = Vec::new();
            for model_id in model_ids {
                match cache
                    .entries
                    .get(model_id)
                    .filter(|entry| cache.servable(entry))
                {
                    Some(entry) => {
                        if let Some(record) = &entry.record {
                            applicable.insert(model_id.clone(), Arc::clone(record));
                        }
                    }
                    None => missing.push(model_id.clone()),
                }
            }
            if !missing.is_empty() {
                if loading.is_none() {
                    loading = Some(cache.fill.lock_many(model_ids).await);
                    continue;
                }
                missing.sort_unstable();
                missing.dedup();
                let mut keys = missing.clone();
                keys.extend(
                    missing
                        .iter()
                        .map(|key| crate::model_registry_store::normalize_model_id(key, None)),
                );
                keys.sort_unstable();
                keys.dedup();
                let rows = self
                    .list_by_model_ids(&keys)
                    .await?
                    .into_iter()
                    .map(|row| (row.model_id.clone(), Arc::new(row)))
                    .collect::<HashMap<_, _>>();
                let loaded_at = Instant::now();
                for model_id in missing {
                    // Exact manual IDs (including explicit disables) precede
                    // provider-prefixed aliases of first-party catalog records.
                    let record = rows
                        .get(&model_id)
                        .or_else(|| {
                            let bare =
                                crate::model_registry_store::normalize_model_id(&model_id, None);
                            rows.get(&bare).filter(|row| row.is_known_to_maker())
                        })
                        .filter(|row| row.is_applicable())
                        .cloned();
                    if let Some(record) = &record {
                        applicable.insert(model_id.clone(), Arc::clone(record));
                    }
                    cache.publish(model_id, record, loaded_at, generation);
                }
            }
            if generation == cache.generation.load(Ordering::Acquire) {
                return Ok(applicable);
            }
            loading = None;
        }
    }
    pub async fn list(&self) -> Result<Vec<ModelPriceRecord>, String> {
        let rows = self
            .db
            .read()
            .query_all_raw(self.db.stmt(
                &format!("SELECT {COLUMNS} FROM price_sheets ORDER BY model_id ASC"),
                vec![],
            ))
            .await
            .map_err(|e| e.to_string())?;
        rows.iter().map(row_to_record).collect()
    }

    /// MP-R8: load candidate rows for all distinct pricing keys of one
    /// forwarding request in set-based queries (chunked below the portable
    /// SQLite bound-parameter limit).
    pub async fn list_by_model_ids(
        &self,
        model_ids: &[String],
    ) -> Result<Vec<ModelPriceRecord>, String> {
        let mut records = Vec::new();
        for chunk in model_ids.chunks(100) {
            if chunk.is_empty() {
                continue;
            }
            let placeholders = (1..=chunk.len())
                .map(|index| format!("${index}"))
                .collect::<Vec<_>>()
                .join(", ");
            let rows = self
                .db
                .read()
                .query_all_raw(self.db.stmt(
                    &format!(
                        "SELECT {COLUMNS} FROM price_sheets \
                         WHERE model_id IN ({placeholders})"
                    ),
                    chunk.iter().map(|id| id.clone().into()).collect(),
                ))
                .await
                .map_err(|e| e.to_string())?;
            for row in &rows {
                records.push(row_to_record(row)?);
            }
        }
        Ok(records)
    }

    pub async fn get(&self, model_id: &str) -> Result<Option<ModelPriceRecord>, String> {
        let row = self
            .db
            .read()
            .query_one_raw(self.db.stmt(
                &format!("SELECT {COLUMNS} FROM price_sheets WHERE model_id = $1"),
                vec![model_id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;
        match row {
            Some(row) => Ok(Some(row_to_record(&row)?)),
            None => Ok(None),
        }
    }

    /// Stores what an operator entered and returns the row. An `Err` explains the mistake to them.
    pub async fn save(
        &self,
        model_id: &str,
        input: SaveModelPrice,
    ) -> Result<ModelPriceRecord, String> {
        let model_id = model_id.trim();
        if model_id.is_empty() || model_id.chars().count() > 256 {
            return Err("model_id must be 1-256 characters".to_string());
        }
        let _apply = crate::price_sync::apply_lock().lock().await;
        let mut record = self
            .get(model_id)
            .await?
            .unwrap_or_else(|| ModelPriceRecord {
                model_id: model_id.to_string(),
                official: None,
                source: None,
                origin: serde_json::json!({}),
                retired: false,
                custom: None,
                basis: None,
                enabled: true,
                updated_at: Timestamp::now(),
            });
        record.save(input)?;
        let sql = format!(
            "INSERT INTO price_sheets ({COLUMNS}) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) \
             ON CONFLICT(model_id) DO UPDATE SET custom = excluded.custom, \
             basis = excluded.basis, enabled = excluded.enabled, updated_at = excluded.updated_at"
        );
        let result = self
            .db
            .write()
            .await
            .execute_raw(self.db.stmt(&sql, Vec::from(record.bind_values())))
            .await;
        result.map_err(|e| e.to_string())?;
        self.price_cache.invalidate();
        Ok(record)
    }

    /// MP-A3: `Ok(false)` when the row does not exist.
    pub async fn delete(&self, model_id: &str) -> Result<bool, String> {
        let _apply = crate::price_sync::apply_lock().lock().await;
        let result = self
            .db
            .write()
            .await
            .execute_raw(self.db.stmt(
                "DELETE FROM price_sheets WHERE model_id = $1",
                vec![model_id.into()],
            ))
            .await;
        let deleted = result.map_err(|e| e.to_string())?.rows_affected() > 0;
        if deleted {
            self.price_cache.invalidate();
        }
        Ok(deleted)
    }
}
