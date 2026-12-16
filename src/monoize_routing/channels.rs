use super::store::{MonoizeRoutingStore, opt_bool_to_value, opt_u64_to_value};
use super::types::*;
use super::validation::channel_chat_dialect;
use crate::urp::capabilities::{CapabilityPatch, SamplingConstraints};
use crate::urp::encode::openai_chat::ChatDialect;
use chrono::Utc;
use sea_orm::{ConnectionTrait, Value as SeaValue};
use std::collections::{BTreeMap, HashMap};

impl MonoizeRoutingStore {
    /// CM-CH-EN-1: returns whether `enabled` changed, or `None` for a missing Channel.
    pub async fn set_channel_enabled(
        &self,
        provider_id: &str,
        channel_id: &str,
        enabled: bool,
    ) -> Result<Option<bool>, String> {
        let conn = self.db.write().await;
        let result = conn
            .execute(self.db.stmt(
                "UPDATE monoize_channels SET enabled = $1, updated_at = $2
                 WHERE id = $3 AND provider_id = $4 AND enabled <> $1",
                vec![
                    SeaValue::Int(Some(i32::from(enabled))),
                    Utc::now().to_rfc3339().into(),
                    channel_id.into(),
                    provider_id.into(),
                ],
            ))
            .await
            .map_err(|e| e.to_string())?;
        if result.rows_affected() == 0 {
            return conn
                .query_one(self.db.stmt(
                    "SELECT 1 FROM monoize_channels WHERE id = $1 AND provider_id = $2",
                    vec![channel_id.into(), provider_id.into()],
                ))
                .await
                .map(|row| row.map(|_| false))
                .map_err(|e| e.to_string());
        }
        self.catalog.invalidate();
        Ok(Some(true))
    }

    pub(super) async fn replace_channels_on(
        &self,
        conn: &impl ConnectionTrait,
        provider_id: &str,
        channels: &mut [CreateMonoizeChannelInput],
    ) -> Result<(), String> {
        let existing_rows = conn
            .query_all(self.db.stmt(
                "SELECT id, api_key, responses_json, model_overrides_json
                 FROM monoize_channels
                 WHERE provider_id = $1",
                vec![provider_id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;

        let mut existing = HashMap::with_capacity(existing_rows.len());
        for row in existing_rows {
            let id: String = row.try_get("", "id").map_err(|e| e.to_string())?;
            existing.insert(id, row);
        }

        conn.execute(self.db.stmt(
            "DELETE FROM monoize_channels WHERE provider_id = $1",
            vec![provider_id.into()],
        ))
        .await
        .map_err(|e| e.to_string())?;

        let mut prepared = Vec::with_capacity(channels.len());
        for input in channels.iter_mut() {
            let id = input
                .id
                .clone()
                .unwrap_or_else(|| format!("mono_ch_{}", uuid::Uuid::new_v4().simple()));
            let previous = existing.remove(&id);

            let api_key = match input.api_key.as_deref() {
                Some(k) if !k.trim().is_empty() => k.to_string(),
                _ => previous
                    .as_ref()
                    .ok_or_else(|| {
                        format!(
                            "channel api_key must not be empty for new channel '{}'",
                            input.name
                        )
                    })?
                    .try_get("", "api_key")
                    .map_err(|e| e.to_string())?,
            };
            let responses_json = match (input.responses, input.provider_type, &previous) {
                (Some(Some(options)), _, _) => {
                    Some(serde_json::to_string(&options).map_err(|e| e.to_string())?)
                }
                (None, MonoizeProviderType::Responses, Some(row)) => row
                    .try_get("", "responses_json")
                    .map_err(|e| e.to_string())?,
                _ => None,
            };
            let model_overrides_json = match &mut input.model_overrides {
                Some(entries) => {
                    for entry in entries.iter_mut() {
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
                    serde_json::to_string(entries).map_err(|e| e.to_string())?
                }
                None => match previous {
                    Some(row) => row
                        .try_get("", "model_overrides_json")
                        .map_err(|e| e.to_string())?,
                    None => "[]".to_owned(),
                },
            };
            prepared.push(PreparedChannel {
                id,
                api_key,
                input,
                models: canonicalize_models(&input.models),
                chat_dialect: channel_chat_dialect(input)?,
                responses_json,
                model_overrides_json,
            });
        }
        let now = Utc::now().to_rfc3339();
        self.insert_channels_on(conn, provider_id, &mut prepared, &now)
            .await?;
        self.insert_channel_models_on(conn, &prepared, &now).await?;
        Ok(())
    }

    async fn insert_channels_on(
        &self,
        conn: &impl ConnectionTrait,
        provider_id: &str,
        prepared: &mut [PreparedChannel<'_>],
        now: &str,
    ) -> Result<(), String> {
        const CHANNEL_INSERT_CHUNK_SIZE: usize = 18;
        for chunk in prepared.chunks_mut(CHANNEL_INSERT_CHUNK_SIZE) {
            let mut values: Vec<SeaValue> = Vec::with_capacity(chunk.len() * 30);
            let mut rows = Vec::with_capacity(chunk.len());
            for channel in chunk {
                let start = values.len() + 1;
                let input = channel.input;
                values.extend([
                    channel.id.clone().into(),
                    provider_id.into(),
                    input.name.as_str().into(),
                    input.provider_type.as_str().into(),
                    input.base_url.as_str().into(),
                    std::mem::take(&mut channel.api_key).into(),
                    SeaValue::Int(Some(input.weight)),
                    SeaValue::Int(Some(if input.enabled { 1 } else { 0 })),
                    opt_u64_to_value(
                        input
                            .passive_failure_count_threshold_override
                            .map(|value| value as u64),
                    ),
                    opt_u64_to_value(input.passive_cooldown_seconds_override),
                    opt_u64_to_value(input.passive_window_seconds_override),
                    opt_u64_to_value(input.passive_rate_limit_cooldown_seconds_override),
                    opt_bool_to_value(input.honor_rate_limit_override),
                    opt_u64_to_value(input.active_probe_interval_seconds_override),
                    opt_u64_to_value(
                        input
                            .active_probe_success_threshold_override
                            .map(|value| value as u64),
                    ),
                    input.active_probe_model_override.clone().into(),
                    opt_bool_to_value(input.active_probe_stream_override),
                    opt_bool_to_value(input.affinity_enabled_override),
                    opt_u64_to_value(input.affinity_idle_ttl_seconds_override),
                    input
                        .affinity_failback_mode_override
                        .map(|mode| mode.as_str().to_string())
                        .into(),
                    opt_u64_to_value(input.affinity_failback_delay_seconds_override),
                    normalized_proxy_url(input.proxy_url.as_deref()).into(),
                    normalized_extra_headers_json(input.extra_headers.as_ref()).into(),
                    opt_bool_to_value(input.session_affinity_auto),
                    opt_bool_to_value(input.websocket_supported),
                    channel.responses_json.take().into(),
                    channel
                        .chat_dialect
                        .map(|dialect| dialect.as_str().to_string())
                        .into(),
                    std::mem::take(&mut channel.model_overrides_json).into(),
                    now.into(),
                    now.into(),
                ]);
                rows.push(format!(
                    "({})",
                    (start..=values.len())
                        .map(|index| format!("${index}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            conn.execute(self.db.stmt(
                &format!(
                    "INSERT INTO monoize_channels
                     (id, provider_id, name, provider_type, base_url, api_key, weight, enabled,
                      passive_failure_count_threshold_override, passive_cooldown_seconds_override,
                      passive_window_seconds_override, passive_rate_limit_cooldown_seconds_override,
                      honor_rate_limit_override, active_probe_interval_seconds_override,
                      active_probe_success_threshold_override, active_probe_model_override, active_probe_stream_override,
                      affinity_enabled_override, affinity_idle_ttl_seconds_override,
                      affinity_failback_mode_override, affinity_failback_delay_seconds_override,
                      proxy_url,
                      extra_headers,
                      session_affinity_auto,
                      websocket_supported,
                      responses_json,
                      chat_dialect,
                      model_overrides_json,
                      created_at, updated_at)
                     VALUES {}",
                    rows.join(", ")
                ),
                values,
            ))
            .await
            .map_err(|e| e.to_string())?;
        }

        Ok(())
    }

    async fn insert_channel_models_on(
        &self,
        conn: &impl ConnectionTrait,
        prepared: &[PreparedChannel<'_>],
        now: &str,
    ) -> Result<(), String> {
        let model_rows = prepared
            .iter()
            .flat_map(|channel| {
                channel
                    .models
                    .iter()
                    .map(|(model, entry)| (channel.id.clone(), model.clone(), entry.clone()))
            })
            .collect::<Vec<_>>();
        const MODEL_INSERT_CHUNK_SIZE: usize = 66;
        for chunk in model_rows.chunks(MODEL_INSERT_CHUNK_SIZE) {
            let mut values: Vec<SeaValue> = Vec::with_capacity(chunk.len() * 6);
            let mut rows = Vec::with_capacity(chunk.len());
            for (channel_id, model, entry) in chunk {
                let start = values.len() + 1;
                values.extend([
                    format!("mono_ch_model_{}", uuid::Uuid::new_v4().simple()).into(),
                    channel_id.clone().into(),
                    model.clone().into(),
                    entry.redirect.clone().into(),
                    entry.multiplier.to_string().into(),
                    now.into(),
                ]);
                rows.push(format!(
                    "({})",
                    (start..start + 6)
                        .map(|index| format!("${index}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            conn.execute(self.db.stmt(
                &format!(
                    "INSERT INTO monoize_channel_models
                     (id, channel_id, model_name, redirect, multiplier, created_at)
                     VALUES {}",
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

struct PreparedChannel<'a> {
    id: String,
    api_key: String,
    input: &'a CreateMonoizeChannelInput,
    models: HashMap<String, MonoizeModelEntry>,
    chat_dialect: Option<ChatDialect>,
    responses_json: Option<String>,
    model_overrides_json: String,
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

fn canonicalize_models(
    models: &HashMap<String, MonoizeModelEntry>,
) -> HashMap<String, MonoizeModelEntry> {
    let mut out = HashMap::new();
    for (model, entry) in models {
        let model = model.trim();
        if model.is_empty() {
            continue;
        }
        out.insert(
            model.to_string(),
            MonoizeModelEntry {
                redirect: entry
                    .redirect
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string),
                multiplier: entry.multiplier,
            },
        );
    }
    out
}
