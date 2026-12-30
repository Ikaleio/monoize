use super::store::{MonoizeRoutingStore, opt_bool_to_value, opt_u64_to_value};
use jiff::Timestamp;
use monoize_core::monoize_routing::validation::channel_chat_dialect;
use monoize_core::monoize_routing::*;
use monoize_core::urp::{
    ChatDialect,
    capabilities::{CapabilityPatch, SamplingConstraints},
};
use sea_orm::{ConnectionTrait, Value as SeaValue};
use std::collections::{BTreeMap, HashMap};

mod edit;
pub(crate) use edit::ChannelEdit;

fn new_channel_id() -> String {
    format!("mono_ch_{}", uuid::Uuid::new_v4().simple())
}

impl MonoizeRoutingStore {
    /// Change just the enabled flag. Roll back the parent CAS for a no-op.
    pub(crate) async fn set_channel_enabled(
        &self,
        provider_id: &str,
        channel_id: &str,
        enabled: bool,
        expected: Option<Timestamp>,
    ) -> Result<Option<(MonoizeProvider, bool)>, String> {
        let db = &self.db;
        let conn = db.begin_write().await.map_err(|e| e.to_string())?;
        self.bump_provider_version(&*conn, provider_id, expected)
            .await?;
        let result = conn
            .execute_raw(db.stmt(
                "UPDATE monoize_channels SET enabled = $1, updated_at = $2
                 WHERE id = $3 AND provider_id = $4 AND enabled <> $1",
                vec![
                    SeaValue::Int(Some(i32::from(enabled))),
                    crate::timestamps::rfc3339(Timestamp::now()).into(),
                    channel_id.into(),
                    provider_id.into(),
                ],
            ))
            .await
            .map_err(|e| e.to_string())?;
        if result.rows_affected() == 0 {
            conn.rollback().await.map_err(|e| e.to_string())?;
            return Ok(self
                .get_provider(provider_id)
                .await?
                .filter(|provider| provider.channels.iter().any(|c| c.id == channel_id))
                .map(|provider| (provider, false)));
        }
        let provider = self.read_written_provider(&conn, provider_id).await?;
        crate::settings::bump_routing_epoch_in_tx(db, &conn).await?;
        conn.commit().await.map_err(|e| e.to_string())?;
        self.invalidate_routing_catalog();
        Ok(Some((provider, true)))
    }

    /// The provider CAS protects the initial snapshot and every child write.
    pub(super) async fn apply_channel_delta(
        &self,
        conn: &impl ConnectionTrait,
        provider_id: &str,
        before: &[MonoizeChannel],
        channels: &mut [CreateMonoizeChannelInput],
        first_position: usize,
    ) -> Result<(), String> {
        let mut existing: HashMap<_, _> = before
            .iter()
            .enumerate()
            .map(|(index, channel)| (channel.id.as_str(), (index, channel)))
            .collect();
        let now = crate::timestamps::rfc3339(Timestamp::now());
        let mut inserts = Vec::new();
        let mut model_rows = Vec::new();
        for (position, input) in channels.iter_mut().enumerate() {
            let id = input.id.take().unwrap_or_else(new_channel_id);
            let prior = existing.remove(id.as_str());
            let old = prior.map(|(_, channel)| channel);
            let mut fields = channel_fields(input, old)?;
            if prior.is_none_or(|(index, _)| index != position) {
                let position =
                    i32::try_from(first_position + position).map_err(|_| "too many channels")?;
                fields.push(("channel_position", position.into()));
            }
            let models = &mut input.models;
            canonicalize_models(models);
            if let Some(channel) = old {
                let removed = channel
                    .models
                    .keys()
                    .filter(|name| !models.contains_key(*name))
                    .map(String::as_str)
                    .collect::<Vec<_>>();
                self.remove_channel_models(conn, &id, &removed).await?;
                models.retain(|name, entry| channel.models.get(name) != Some(entry));
                if !fields.is_empty() || !models.is_empty() || !removed.is_empty() {
                    fields.push(("updated_at", now.as_str().into()));
                    self.update_channel_on(conn, provider_id, &id, fields)
                        .await?;
                }
            } else {
                fields.push(("created_at", now.as_str().into()));
                fields.push(("updated_at", now.as_str().into()));
                fields.push(("provider_id", provider_id.into()));
                fields.push(("id", id.as_str().into()));
                inserts.push(fields);
            }
            model_rows.extend(
                models
                    .drain()
                    .map(|(name, entry)| (id.clone(), name, entry)),
            );
        }
        // Cascades affect only the models of channels actually removed.
        for id in existing.into_keys() {
            conn.execute_raw(self.db.stmt(
                "DELETE FROM monoize_channels WHERE provider_id = $1 AND id = $2",
                vec![provider_id.into(), id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;
        }
        self.insert_channels_on(conn, &mut inserts).await?;
        self.upsert_channel_models_on(conn, &mut model_rows, &now)
            .await
    }

    async fn update_channel_on(
        &self,
        conn: &impl ConnectionTrait,
        provider_id: &str,
        channel_id: &str,
        fields: ChannelFields,
    ) -> Result<(), String> {
        let mut values: Vec<SeaValue> = vec![provider_id.into(), channel_id.into()];
        let mut assignments = Vec::with_capacity(fields.len());
        for (column, value) in fields {
            values.push(value);
            assignments.push(format!("{column} = ${}", values.len()));
        }
        let sql = format!(
            "UPDATE monoize_channels SET {} WHERE provider_id = $1 AND id = $2",
            assignments.join(", ")
        );
        let result = conn
            .execute_raw(self.db.stmt(&sql, values))
            .await
            .map_err(|e| e.to_string())?;
        if result.rows_affected() != 1 {
            return Err(Self::PROVIDER_CONFLICT.to_string());
        }
        Ok(())
    }

    async fn remove_channel_models(
        &self,
        conn: &impl ConnectionTrait,
        channel_id: &str,
        removed: &[&str],
    ) -> Result<(), String> {
        for chunk in removed.chunks(500) {
            let mut values = vec![SeaValue::from(channel_id)];
            values.extend(chunk.iter().copied().map(SeaValue::from));
            let sql = format!(
                "DELETE FROM monoize_channel_models WHERE channel_id = $1 AND model_name IN ({})",
                placeholders(2, values.len()),
            );
            conn.execute_raw(self.db.stmt(&sql, values))
                .await
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    async fn insert_channels_on(
        &self,
        conn: &impl ConnectionTrait,
        inserts: &mut [ChannelFields],
    ) -> Result<(), String> {
        for chunk in inserts.chunks_mut(18) {
            // Inserts always contain every field in declaration order.
            let columns = chunk[0]
                .iter()
                .map(|(name, _)| *name)
                .collect::<Vec<_>>()
                .join(", ");
            let mut values = Vec::with_capacity(chunk.len() * chunk[0].len());
            let mut rows = Vec::with_capacity(chunk.len());
            for fields in chunk {
                let start = values.len() + 1;
                values.extend(fields.drain(..).map(|(_, value)| value));
                rows.push(format!("({})", placeholders(start, values.len())));
            }
            let sql = format!(
                "INSERT INTO monoize_channels ({columns}) VALUES {}",
                rows.join(", ")
            );
            conn.execute_raw(self.db.stmt(&sql, values))
                .await
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    async fn upsert_channel_models_on(
        &self,
        conn: &impl ConnectionTrait,
        model_rows: &mut [(String, String, MonoizeModelEntry)],
        now: &str,
    ) -> Result<(), String> {
        const MODEL_INSERT_CHUNK_SIZE: usize = 66;
        for chunk in model_rows.chunks_mut(MODEL_INSERT_CHUNK_SIZE) {
            let mut values: Vec<SeaValue> = Vec::with_capacity(chunk.len() * 5);
            let mut rows = Vec::with_capacity(chunk.len());
            for (channel_id, model, entry) in chunk {
                let start = values.len() + 1;
                values.extend([
                    format!("mono_ch_model_{}", uuid::Uuid::new_v4().simple()).into(),
                    std::mem::take(channel_id).into(),
                    std::mem::take(model).into(),
                    entry.redirect.take().into(),
                    now.into(),
                ]);
                rows.push(format!("({})", placeholders(start, values.len())));
            }
            conn.execute_raw(self.db.stmt(
                &format!(
                    "INSERT INTO monoize_channel_models
                     (id, channel_id, model_name, redirect, created_at)
                     VALUES {}
                     ON CONFLICT (channel_id, model_name) DO UPDATE
                     SET redirect = excluded.redirect",
                    rows.join(", ")
                ),
                values,
            ))
            .await
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

type ChannelFields = Vec<(&'static str, SeaValue)>;

fn placeholders(first: usize, last: usize) -> String {
    (first..=last)
        .map(|i| format!("${i}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn channel_fields(
    input: &mut CreateMonoizeChannelInput,
    old: Option<&MonoizeChannel>,
) -> Result<ChannelFields, String> {
    let mut fields = ChannelFields::new();
    macro_rules! field {
        ($name:ident, $encoded:expr) => {
            if old.is_none_or(|prev| prev.$name != input.$name) {
                fields.push((stringify!($name), $encoded));
            }
        };
    }
    field!(name, input.name.as_str().into());
    field!(provider_type, input.provider_type.as_str().into());
    field!(base_url, input.base_url.as_str().into());
    if let Some(key) = input.api_key.take().filter(|key| !key.trim().is_empty()) {
        if old.is_none_or(|prev| prev.api_key != key) {
            fields.push(("api_key", key.into()));
        }
    } else if old.is_none() {
        return Err(format!(
            "channel api_key must not be empty for new channel '{}'",
            input.name
        ));
    }
    field!(weight, input.weight.into());
    field!(enabled, i32::from(input.enabled).into());
    macro_rules! integer {
        ($($name:ident),+) => {
            $(field!($name, opt_u64_to_value(input.$name.map(u64::from)));)+
        };
    }
    integer!(
        passive_failure_count_threshold_override,
        passive_cooldown_seconds_override,
        passive_window_seconds_override,
        passive_rate_limit_cooldown_seconds_override,
        active_probe_interval_seconds_override,
        active_probe_success_threshold_override,
        affinity_idle_ttl_seconds_override,
        affinity_failback_delay_seconds_override
    );
    field!(
        honor_rate_limit_override,
        opt_bool_to_value(input.honor_rate_limit_override)
    );
    field!(
        active_probe_model_override,
        input.active_probe_model_override.take().into()
    );
    field!(
        active_probe_stream_override,
        opt_bool_to_value(input.active_probe_stream_override)
    );
    field!(
        affinity_enabled_override,
        opt_bool_to_value(input.affinity_enabled_override)
    );
    field!(
        affinity_failback_mode_override,
        input
            .affinity_failback_mode_override
            .map(|mode| mode.as_str().to_owned())
            .into()
    );
    input.proxy_url = normalized_proxy_url(input.proxy_url.as_deref());
    field!(proxy_url, input.proxy_url.take().into());
    field!(
        ip_version,
        input
            .ip_version
            .map(|version| version.as_str().to_owned())
            .into()
    );
    field!(
        extra_headers,
        normalized_extra_headers_json(input.extra_headers.as_ref()).into()
    );
    field!(
        session_affinity_auto,
        opt_bool_to_value(input.session_affinity_auto)
    );
    field!(
        websocket_supported,
        opt_bool_to_value(input.websocket_supported)
    );
    protocol_fields(input, old, &mut fields)?;
    Ok(fields)
}

fn protocol_fields(
    input: &mut CreateMonoizeChannelInput,
    old: Option<&MonoizeChannel>,
    fields: &mut ChannelFields,
) -> Result<(), String> {
    let dialect = channel_chat_dialect(input)?;
    if old.is_none_or(|prev| prev.chat_dialect != dialect) {
        fields.push((
            "chat_dialect",
            dialect.map(|v| v.as_str().to_owned()).into(),
        ));
    }
    let responses = match input.responses {
        None if input.provider_type == MonoizeProviderType::Responses => {
            old.and_then(|c| c.responses)
        }
        value => value.flatten(),
    };
    if old.is_none_or(|prev| prev.responses != responses) {
        let json = responses
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| e.to_string())?;
        fields.push(("responses_json", json.into()));
    }
    if let Some(entries) = &mut input.model_overrides {
        normalize_overrides(entries);
        if old.is_none_or(|prev| prev.model_overrides != *entries) {
            let json = serde_json::to_string(entries).map_err(|e| e.to_string())?;
            fields.push(("model_overrides_json", json.into()));
        }
    } else if old.is_none() {
        fields.push(("model_overrides_json", "[]".into()));
    }
    Ok(())
}

fn normalize_overrides(entries: &mut [ChannelModelOverride]) {
    for entry in entries {
        if entry.api_type == Some(MonoizeProviderType::ChatCompletion) {
            entry.chat_dialect.get_or_insert(ChatDialect::Generic);
        }
        if let Some(patch) = &mut entry.capabilities {
            if patch.sampling == Some(SamplingConstraints::default()) {
                patch.sampling = None;
            }
            if *patch == CapabilityPatch::default() {
                entry.capabilities = None;
            }
        }
    }
}

/// CP-INV-14: trim and treat empty as NULL (follow-global).
fn normalized_proxy_url(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// CP-INV-15a: trim keys, drop nothing else, canonical JSON with sorted keys;
/// an empty map persists as NULL.
fn normalized_extra_headers_json(raw: Option<&BTreeMap<String, String>>) -> Option<String> {
    let headers = raw?;
    let mut trimmed: BTreeMap<&str, &String> = BTreeMap::new();
    for (key, value) in headers {
        trimmed.insert(key.trim(), value);
    }
    if trimmed.is_empty() {
        return None;
    }
    serde_json::to_string(&trimmed).ok()
}

fn canonicalize_models(models: &mut HashMap<String, MonoizeModelEntry>) {
    let mut renamed = Vec::new();
    for (name, entry) in models.iter_mut() {
        if name.trim() != name {
            renamed.push(name.clone());
        }
        if let Some(redirect) = &entry.redirect {
            let trimmed = redirect.trim();
            if trimmed.is_empty() {
                entry.redirect = None;
            } else if trimmed != redirect {
                entry.redirect = Some(trimmed.to_owned());
            }
        }
    }
    // Validation has already rejected blank keys and collisions after trim.
    for name in renamed {
        if let Some(entry) = models.remove(&name) {
            models.insert(name.trim().to_string(), entry);
        }
    }
}
