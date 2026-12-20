use super::catalog::RoutingCatalog;
use super::decode::*;
use super::types::*;
use crate::db::DbPool;
use crate::db_cache::{SnapshotCache, request_path_ttl};
use crate::users::canonicalize_group_ids;
use jiff::Timestamp;
use sea_orm::{ConnectionTrait, Value as SeaValue};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};

#[derive(Clone)]
pub struct MonoizeRoutingStore {
    backend: RoutingStoreBackend,
}

#[derive(Clone)]
enum RoutingStoreBackend {
    Db {
        db: DbPool,
        catalog: SnapshotCache<RoutingCatalog>,
    },
    Memory(Arc<RwLock<MemoryRoutingState>>),
}

struct MemoryRoutingState {
    providers: Vec<MonoizeProvider>,
    catalog: Arc<RoutingCatalog>,
}

impl MemoryRoutingState {
    fn new(providers: Vec<MonoizeProvider>, advertise_models: &[String]) -> Self {
        let catalog = RoutingCatalog::build_with_advertised(providers.clone(), advertise_models);
        Self {
            providers,
            catalog: Arc::new(catalog),
        }
    }
}

impl MonoizeRoutingStore {
    pub async fn new(db: DbPool) -> Result<Self, String> {
        let store = Self::with_empty_catalog(db, false);
        store.migrate_transform_rule_ids().await?;
        Ok(store)
    }

    /// Replica-side constructor per PRP11: skips canonicalization writes that the
    /// primary already performed on the shared database.
    pub async fn new_read_only(db: DbPool) -> Result<Self, String> {
        Ok(Self::with_empty_catalog(db, true))
    }

    fn with_empty_catalog(db: DbPool, replica: bool) -> Self {
        Self {
            backend: RoutingStoreBackend::Db {
                db,
                catalog: SnapshotCache::new(request_path_ttl(replica)),
            },
        }
    }

    pub fn in_memory(providers: Vec<MonoizeProvider>, advertise_models: Vec<String>) -> Self {
        let state = MemoryRoutingState::new(providers, &advertise_models);
        Self {
            backend: RoutingStoreBackend::Memory(Arc::new(RwLock::new(state))),
        }
    }

    pub fn replace_in_memory(
        &self,
        providers: Vec<MonoizeProvider>,
        advertise_models: Vec<String>,
    ) {
        if let RoutingStoreBackend::Memory(state) = &self.backend {
            let next = MemoryRoutingState::new(providers, &advertise_models);
            *state.write().unwrap_or_else(|e| e.into_inner()) = next;
        }
    }

    pub(super) fn db(&self) -> Result<&DbPool, String> {
        match &self.backend {
            RoutingStoreBackend::Db { db, .. } => Ok(db),
            RoutingStoreBackend::Memory(_) => {
                Err("routing store is read-only in memory mode".into())
            }
        }
    }

    /// DPT-RC4: callers that write routing rows outside this store (the
    /// group-delete cascade) invalidate through this method.
    pub fn invalidate_routing_catalog(&self) {
        if let RoutingStoreBackend::Db { catalog, .. } = &self.backend {
            catalog.invalidate();
        }
    }

    pub(crate) async fn routing_catalog(&self) -> Result<Arc<RoutingCatalog>, String> {
        let catalog = match &self.backend {
            RoutingStoreBackend::Db { catalog, .. } => catalog,
            RoutingStoreBackend::Memory(state) => {
                return Ok(state
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .catalog
                    .clone());
            }
        };
        catalog
            .get_or_load(|| {
                let store = self.clone();
                async move { Ok(RoutingCatalog::build(store.list_providers().await?)) }
            })
            .await
    }

    pub async fn provider_count(&self) -> Result<i64, String> {
        let db = match &self.backend {
            RoutingStoreBackend::Db { db, .. } => db,
            RoutingStoreBackend::Memory(state) => {
                return Ok(state
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .providers
                    .len() as i64);
            }
        };
        let row = db
            .read()
            .query_one_raw(db.stmt("SELECT COUNT(*) as cnt FROM monoize_providers", vec![]))
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "count query returned no rows".to_string())?;
        row.try_get("", "cnt").map_err(|e| e.to_string())
    }

    async fn load_channels_bulk(
        &self,
        read: &sea_orm::DatabaseTransaction,
        provider_id: Option<&str>,
    ) -> Result<HashMap<String, Vec<MonoizeChannel>>, String> {
        let db = self.db()?;
        let provider_filter = if provider_id.is_some() {
            " WHERE provider_id = $1"
        } else {
            ""
        };
        let values = provider_id.map(|id| vec![id.into()]).unwrap_or_default();
        let channel_rows = read
            .query_all_raw(db.stmt(
                &format!(
                    "SELECT id, provider_id, name, base_url, api_key, weight, enabled,
                            provider_type, passive_failure_count_threshold_override,
                            passive_cooldown_seconds_override, passive_window_seconds_override,
                            passive_rate_limit_cooldown_seconds_override,
                            honor_rate_limit_override, active_probe_interval_seconds_override,
                            active_probe_success_threshold_override, active_probe_model_override, active_probe_stream_override,
                            affinity_enabled_override, affinity_idle_ttl_seconds_override,
                            affinity_failback_mode_override, affinity_failback_delay_seconds_override,
                            proxy_url, extra_headers, session_affinity_auto, websocket_supported,
                            responses_json, chat_dialect, model_overrides_json
                     FROM monoize_channels{provider_filter}
                     ORDER BY channel_position ASC, created_at ASC, id ASC"
                ),
                values,
            ))
            .await
            .map_err(|e| e.to_string())?;

        let (model_sql, model_values) = if let Some(provider_id) = provider_id {
            (
                "SELECT cm.channel_id, cm.model_name, cm.redirect
                 FROM monoize_channel_models cm
                 JOIN monoize_channels c ON c.id = cm.channel_id
                 WHERE c.provider_id = $1
                 ORDER BY cm.channel_id ASC, cm.model_name ASC",
                vec![provider_id.into()],
            )
        } else {
            (
                "SELECT channel_id, model_name, redirect
                 FROM monoize_channel_models
                 ORDER BY channel_id ASC, model_name ASC",
                vec![],
            )
        };
        let model_rows = read
            .query_all_raw(db.stmt(model_sql, model_values))
            .await
            .map_err(|e| e.to_string())?;
        let mut models_by_channel: HashMap<String, HashMap<String, MonoizeModelEntry>> =
            HashMap::new();
        for row in model_rows {
            let channel_id: String = row.try_get("", "channel_id").map_err(|e| e.to_string())?;
            let model_name: String = row.try_get("", "model_name").map_err(|e| e.to_string())?;
            let entry = decode_channel_model_entry(&row, &channel_id)?;
            models_by_channel
                .entry(channel_id)
                .or_default()
                .insert(model_name, entry);
        }

        let mut channels_by_provider: HashMap<String, Vec<MonoizeChannel>> = HashMap::new();
        for row in channel_rows {
            let provider_id: String = row.try_get("", "provider_id").map_err(|e| e.to_string())?;
            let channel_id: String = row.try_get("", "id").map_err(|e| e.to_string())?;
            channels_by_provider
                .entry(provider_id)
                .or_default()
                .push(decode_channel_row(
                    &row,
                    models_by_channel.remove(&channel_id).unwrap_or_default(),
                )?);
        }
        Ok(channels_by_provider)
    }

    pub async fn list_providers(&self) -> Result<Vec<MonoizeProvider>, String> {
        let db = match &self.backend {
            RoutingStoreBackend::Db { db, .. } => db,
            RoutingStoreBackend::Memory(state) => {
                return Ok(state
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .providers
                    .clone());
            }
        };
        let read = db.read_snapshot().await?;
        let rows = read
            .query_all_raw(db.stmt(
                r#"SELECT id, name, max_retries, channel_max_retries,
                          channel_retry_interval_ms, circuit_breaker_enabled,
                          per_model_circuit_break, transforms,
                          media_policy_json, downstream_wire_json, capability_overrides_json,
                          honor_rate_limit_override, active_probe_interval_seconds_override,
                          active_probe_success_threshold_override, active_probe_model_override, active_probe_stream_override,
                          request_timeout_ms_override, extra_fields_whitelist,
                          strip_cross_protocol_nested_extra, group_ids,
                          allow_free_when_unpriced_override,
                          allow_free_when_missing_usage_override,
                          enabled, priority, created_at, updated_at
                   FROM monoize_providers
                   ORDER BY priority ASC, created_at ASC, id ASC"#,
                vec![],
            ))
            .await
            .map_err(|e| e.to_string())?;

        let mut channels_by_provider = self.load_channels_bulk(&read, None).await?;
        read.commit().await.map_err(|e| e.to_string())?;
        rows.iter()
            .map(|row| {
                let id: String = row.try_get("", "id").map_err(|e| e.to_string())?;
                decode_provider_row(row, channels_by_provider.remove(&id).unwrap_or_default())
            })
            .collect()
    }

    pub async fn list_available_model_names(&self) -> Result<Vec<String>, String> {
        Ok(self.routing_catalog().await?.models.names())
    }

    pub(crate) async fn model_index(&self) -> Result<Arc<super::discovery::ModelIndex>, String> {
        Ok(Arc::clone(&self.routing_catalog().await?.models))
    }

    /// DPT-RC3: providers serving `model`, each reduced to the qualifying
    /// channels with `models` holding only the `model` entry.
    pub async fn list_providers_for_model(
        &self,
        model: &str,
    ) -> Result<Arc<[MonoizeProvider]>, String> {
        Ok(self.routing_catalog().await?.providers_for_model(model))
    }

    pub async fn list_active_probe_candidates(&self) -> Result<Vec<MonoizeProvider>, String> {
        let db = match &self.backend {
            RoutingStoreBackend::Db { db, .. } => db,
            RoutingStoreBackend::Memory(_) => {
                let mut providers = self.list_providers().await?;
                providers.retain_mut(|provider| {
                    provider
                        .channels
                        .retain(|c| c.enabled && c.weight > 0 && c.has_any_models());
                    provider.enabled
                        && provider.circuit_breaker_enabled
                        && !provider.channels.is_empty()
                });
                return Ok(providers);
            }
        };
        let read = db.read_snapshot().await?;
        let provider_rows = read
            .query_all_raw(db.stmt(
                r#"SELECT id, name, max_retries, channel_max_retries,
                          channel_retry_interval_ms, circuit_breaker_enabled,
                          per_model_circuit_break, transforms,
                          media_policy_json, downstream_wire_json, capability_overrides_json,
                          honor_rate_limit_override, active_probe_interval_seconds_override,
                          active_probe_success_threshold_override, active_probe_model_override, active_probe_stream_override,
                          request_timeout_ms_override, extra_fields_whitelist,
                          strip_cross_protocol_nested_extra, group_ids,
                          allow_free_when_unpriced_override,
                          allow_free_when_missing_usage_override,
                          enabled, priority, created_at, updated_at
                   FROM monoize_providers
                   WHERE circuit_breaker_enabled = 1
                     AND enabled = 1
                     AND EXISTS (
                         SELECT 1
                         FROM monoize_channels c
                         WHERE c.provider_id = monoize_providers.id
                           AND c.enabled = 1
                           AND c.weight > 0
                     )
                   ORDER BY priority ASC, created_at ASC, id ASC"#,
                vec![],
            ))
            .await
            .map_err(|e| e.to_string())?;
        if provider_rows.is_empty() {
            read.commit().await.map_err(|e| e.to_string())?;
            return Ok(Vec::new());
        }
        let channel_model_rows = read
            .query_all_raw(db.stmt(
                r#"SELECT c.id, c.provider_id, c.name, c.base_url, c.api_key, c.weight, c.enabled,
                          c.provider_type, c.passive_failure_count_threshold_override,
                          c.passive_cooldown_seconds_override, c.passive_window_seconds_override,
                          c.passive_rate_limit_cooldown_seconds_override,
                          c.honor_rate_limit_override, c.active_probe_interval_seconds_override,
                          c.active_probe_success_threshold_override, c.active_probe_model_override, c.active_probe_stream_override,
                          c.affinity_enabled_override, c.affinity_idle_ttl_seconds_override,
                          c.affinity_failback_mode_override, c.affinity_failback_delay_seconds_override,
                          c.proxy_url, c.extra_headers, c.session_affinity_auto, c.websocket_supported,
                          c.responses_json, c.chat_dialect, c.model_overrides_json, cm.model_name, cm.redirect
                   FROM monoize_channels c
                   JOIN monoize_providers p ON p.id = c.provider_id
                   JOIN monoize_channel_models cm ON cm.channel_id = c.id
                   WHERE p.circuit_breaker_enabled = 1
                     AND p.enabled = 1
                     AND c.enabled = 1
                     AND c.weight > 0
                   ORDER BY c.channel_position ASC, c.created_at ASC, c.id ASC, cm.model_name ASC"#,
                vec![],
            ))
            .await
            .map_err(|e| e.to_string())?;

        read.commit().await.map_err(|e| e.to_string())?;
        let mut channels_by_provider: HashMap<String, Vec<MonoizeChannel>> = HashMap::new();
        let mut channel_positions: HashMap<(String, String), usize> = HashMap::new();
        for row in channel_model_rows {
            let provider_id: String = row.try_get("", "provider_id").map_err(|e| e.to_string())?;
            let channel_id: String = row.try_get("", "id").map_err(|e| e.to_string())?;
            let model_name: String = row.try_get("", "model_name").map_err(|e| e.to_string())?;
            let model_entry = decode_channel_model_entry(&row, &channel_id)?;
            let channels = channels_by_provider.entry(provider_id.clone()).or_default();
            if let Some(index) = channel_positions.get(&(provider_id.clone(), channel_id.clone())) {
                channels[*index].models.insert(model_name, model_entry);
            } else {
                let index = channels.len();
                let models = HashMap::from([(model_name, model_entry)]);
                channels.push(decode_channel_row(&row, models)?);
                channel_positions.insert((provider_id, channel_id), index);
            }
        }
        provider_rows
            .iter()
            .map(|row| {
                let id: String = row.try_get("", "id").map_err(|e| e.to_string())?;
                decode_provider_row(row, channels_by_provider.remove(&id).unwrap_or_default())
            })
            .collect()
    }

    /// GR-I2/GR-C3 for the provider group set: canonicalize, replace an empty
    /// selection with the default group id, and require every id to reference
    /// an existing registry row.
    pub(super) async fn resolve_provider_group_ids(
        &self,
        group_ids: &[String],
    ) -> Result<Vec<String>, String> {
        let db = self.db()?;
        let group_ids = canonicalize_group_ids(group_ids);
        if group_ids.len() > 32 {
            return Err("at most 32 groups can be selected".to_string());
        }
        if group_ids.is_empty() {
            let row = db
                .read()
                .query_one_raw(db.stmt(
                    "SELECT id FROM monoize_groups ORDER BY sort_order ASC, created_at ASC, id ASC LIMIT 1",
                    vec![],
                ))
                .await
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "at least one group must exist before creating a provider".to_string())?;
            let first_id: String = row.try_get("", "id").map_err(|e| e.to_string())?;
            return Ok(vec![first_id]);
        }
        let placeholders = (1..=group_ids.len())
            .map(|i| format!("${i}"))
            .collect::<Vec<_>>()
            .join(",");
        let rows = db
            .read()
            .query_all_raw(db.stmt(
                &format!("SELECT id FROM monoize_groups WHERE id IN ({placeholders})"),
                group_ids.iter().map(|id| id.as_str().into()).collect(),
            ))
            .await
            .map_err(|e| e.to_string())?;
        let known = rows
            .into_iter()
            .map(|row| row.try_get::<String>("", "id"))
            .collect::<Result<HashSet<_>, _>>()
            .map_err(|e| e.to_string())?;
        if let Some(id) = group_ids.iter().find(|id| !known.contains(*id)) {
            return Err(format!("unknown group id: {id}"));
        }
        Ok(group_ids)
    }

    /// WS2e: write Channel WebSocket memory only when the stored value is NULL.
    /// Returns true when this statement changed a row.
    pub async fn remember_channel_websocket_supported(
        &self,
        channel_id: &str,
        supported: bool,
    ) -> Result<bool, String> {
        let db = self.db()?;
        let tx = db.begin_write().await.map_err(|e| e.to_string())?;
        // Lock the owning Provider before the Channel, as in dashboard edits.
        if !self
            .bump_provider_version_for_channel(&*tx, channel_id)
            .await?
        {
            return Ok(false);
        }
        let result = tx
            .execute_raw(db.stmt(
                "UPDATE monoize_channels
                 SET websocket_supported = $1, updated_at = $2
                 WHERE id = $3 AND websocket_supported IS NULL",
                vec![
                    opt_bool_to_value(Some(supported)),
                    crate::timestamps::rfc3339(Timestamp::now()).into(),
                    channel_id.into(),
                ],
            ))
            .await
            .map_err(|e| e.to_string())?;
        if result.rows_affected() == 0 {
            return Ok(false);
        }
        tx.commit().await.map_err(|e| e.to_string())?;
        self.invalidate_routing_catalog();
        Ok(true)
    }

    pub async fn get_provider(&self, id: &str) -> Result<Option<MonoizeProvider>, String> {
        let db = match &self.backend {
            RoutingStoreBackend::Db { db, .. } => db,
            RoutingStoreBackend::Memory(state) => {
                let state = state.read().unwrap_or_else(|e| e.into_inner());
                return Ok(state.providers.iter().find(|p| p.id == id).cloned());
            }
        };
        let read = db.read_snapshot().await?;
        let provider = self.get_provider_on(&read, id).await?;
        read.commit().await.map_err(|e| e.to_string())?;
        Ok(provider)
    }

    pub(super) async fn get_provider_on(
        &self,
        read: &sea_orm::DatabaseTransaction,
        id: &str,
    ) -> Result<Option<MonoizeProvider>, String> {
        let row = read
            .query_one_raw(self.db()?.stmt(
                r#"SELECT id, name, max_retries, channel_max_retries,
                          channel_retry_interval_ms, circuit_breaker_enabled,
                          per_model_circuit_break, transforms,
                          media_policy_json, downstream_wire_json, capability_overrides_json,
                          honor_rate_limit_override, active_probe_interval_seconds_override,
                          active_probe_success_threshold_override, active_probe_model_override, active_probe_stream_override,
                          request_timeout_ms_override, extra_fields_whitelist,
                          strip_cross_protocol_nested_extra, group_ids,
                          allow_free_when_unpriced_override,
                          allow_free_when_missing_usage_override,
                          enabled, priority, created_at, updated_at
                   FROM monoize_providers
                   WHERE id = $1"#,
                vec![id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;

        let Some(row) = row else {
            return Ok(None);
        };
        let mut channels_by_provider = self.load_channels_bulk(read, Some(id)).await?;
        Ok(Some(decode_provider_row(
            &row,
            channels_by_provider.remove(id).unwrap_or_default(),
        )?))
    }
}

pub(super) fn opt_bool_to_value(v: Option<bool>) -> SeaValue {
    match v {
        Some(b) => SeaValue::Int(Some(if b { 1 } else { 0 })),
        None => SeaValue::Int(None),
    }
}

pub(super) fn opt_u64_to_value(v: Option<u64>) -> SeaValue {
    match v {
        Some(n) => SeaValue::Int(Some(n as i32)),
        None => SeaValue::Int(None),
    }
}
