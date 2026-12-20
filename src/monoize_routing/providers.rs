use super::decode::serialize_provider_group_ids_json;
use super::runtime::provider_reorder_max_ids;
use super::store::{MonoizeRoutingStore, opt_bool_to_value, opt_u64_to_value};
use super::types::*;
use super::validation::*;
use crate::legacy_transform_migration::{lower_legacy_transform_rules, lower_legacy_update};
use crate::media::MediaPolicy;
use crate::urp::wire_options::DownstreamWireOptions;
use jiff::Timestamp;
use sea_orm::{ConnectionTrait, Value as SeaValue};
use std::collections::HashSet;

fn validate_provider_policies(
    media: Option<&MediaPolicy>,
    wire: Option<&DownstreamWireOptions>,
) -> Result<(), String> {
    if media.is_some_and(MediaPolicy::has_output_rules) {
        return Err(
            "output media policies are only configurable on global settings or API keys".into(),
        );
    }
    if wire.is_some_and(|wire| !wire.is_empty()) {
        return Err(
            "client response format options are only configurable on global settings or API keys"
                .into(),
        );
    }
    Ok(())
}

struct ProviderUpdateBuilder {
    set_clauses: Vec<String>,
    values: Vec<SeaValue>,
}

impl ProviderUpdateBuilder {
    fn new() -> Self {
        Self {
            set_clauses: Vec::new(),
            values: Vec::new(),
        }
    }

    fn push(&mut self, column: &str, value: SeaValue) {
        let index = self.values.len() + 1;
        self.set_clauses.push(format!("{column} = ${index}"));
        self.values.push(value);
    }

    fn push_i32(&mut self, column: &str, value: Option<i32>) {
        if let Some(v) = value {
            self.push(column, SeaValue::Int(Some(v)));
        }
    }

    fn push_json(
        &mut self,
        column: &str,
        value: &Option<impl serde::Serialize>,
    ) -> Result<(), String> {
        if let Some(value) = value {
            self.push(
                column,
                serde_json::to_string(value)
                    .map_err(|e| e.to_string())?
                    .into(),
            );
        }
        Ok(())
    }

    fn push_bool(&mut self, column: &str, value: Option<bool>) {
        if let Some(v) = value {
            self.push(column, SeaValue::Int(Some(i32::from(v))));
        }
    }

    fn push_opt_bool(&mut self, column: &str, value: Option<Option<bool>>) {
        if let Some(v) = value {
            self.push(column, opt_bool_to_value(v));
        }
    }

    fn push_opt_u64(&mut self, column: &str, value: Option<Option<u64>>) {
        if let Some(v) = value {
            self.push(column, opt_u64_to_value(v));
        }
    }
}

fn next_version(previous: Timestamp) -> Result<Timestamp, String> {
    // A clock tick is not a version: clocks can stall or move backwards.
    previous
        .checked_add(jiff::SignedDuration::from_nanos(1))
        .map(|next| next.max(Timestamp::now()))
        .map_err(|_| "provider timestamp overflow".to_string())
}

impl MonoizeRoutingStore {
    pub(crate) const PROVIDER_CONFLICT: &'static str = "provider_conflict";

    // All writers take the parent first. Compare the parsed timestamp with
    // the UI token but bind the original text for a byte-exact database CAS
    // (legacy offsets and fractional-second precision can differ).
    async fn write_provider_version(
        &self,
        conn: &impl ConnectionTrait,
        id: &str,
        expected: Option<Timestamp>,
        mut update: ProviderUpdateBuilder,
    ) -> Result<(), String> {
        let db = self.db()?;
        let row = conn
            .query_one_raw(db.stmt(
                "SELECT updated_at FROM monoize_providers WHERE id = $1",
                vec![id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "provider not found".to_string())?;
        let raw: String = row.try_get("", "updated_at").map_err(|e| e.to_string())?;
        let current = raw.parse::<Timestamp>().map_err(|e| e.to_string())?;
        if expected.is_some_and(|version| version != current) {
            return Err(Self::PROVIDER_CONFLICT.to_string());
        }
        update.push(
            "updated_at",
            crate::timestamps::rfc3339(next_version(current)?).into(),
        );
        let id_index = update.values.len() + 1;
        let version_index = id_index + 1;
        update.values.extend([SeaValue::from(id), raw.into()]);
        let sql = format!(
            "UPDATE monoize_providers SET {} WHERE id = ${id_index} AND updated_at = ${version_index}",
            update.set_clauses.join(", ")
        );
        let result = conn
            .execute_raw(db.stmt(&sql, update.values))
            .await
            .map_err(|e| e.to_string())?;
        if result.rows_affected() != 1 {
            return Err(Self::PROVIDER_CONFLICT.to_string());
        }
        Ok(())
    }

    pub(super) async fn bump_provider_version(
        &self,
        conn: &impl ConnectionTrait,
        id: &str,
        expected: Option<Timestamp>,
    ) -> Result<(), String> {
        self.write_provider_version(conn, id, expected, ProviderUpdateBuilder::new())
            .await
    }

    pub(super) async fn bump_provider_version_for_channel(
        &self,
        conn: &impl ConnectionTrait,
        channel_id: &str,
    ) -> Result<bool, String> {
        let Some(channel) = conn
            .query_one_raw(self.db()?.stmt(
                "SELECT c.provider_id, p.updated_at FROM monoize_channels c
                 JOIN monoize_providers p ON p.id = c.provider_id
                 WHERE c.id = $1 AND c.websocket_supported IS NULL",
                vec![channel_id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?
        else {
            return Ok(false);
        };
        let id: String = channel
            .try_get("", "provider_id")
            .map_err(|e| e.to_string())?;
        let raw: String = channel
            .try_get("", "updated_at")
            .map_err(|e| e.to_string())?;
        let version = raw.parse::<Timestamp>().map_err(|e| e.to_string())?;
        match self.bump_provider_version(conn, &id, Some(version)).await {
            Ok(()) => Ok(true),
            Err(e) if e == Self::PROVIDER_CONFLICT || e == "provider not found" => Ok(false),
            Err(e) => Err(e),
        }
    }

    async fn next_provider_priority(&self, txn: &impl ConnectionTrait) -> Result<i32, String> {
        let db = self.db()?;
        if db.is_postgres() {
            txn.execute_unprepared("LOCK TABLE monoize_providers IN SHARE ROW EXCLUSIVE MODE")
                .await
                .map_err(|e| e.to_string())?;
        }
        let row = txn
            .query_one_raw(db.stmt(
                "SELECT CAST(MAX(priority) AS BIGINT) AS max_p FROM monoize_providers",
                vec![],
            ))
            .await
            .map_err(|e| e.to_string())?;
        let max_priority = row
            .map(|row| {
                row.try_get::<Option<i64>>("", "max_p")
                    .map_err(|e| e.to_string())
            })
            .transpose()?
            .flatten();
        let next = max_priority
            .unwrap_or(-1)
            .checked_add(1)
            .ok_or_else(|| "provider priority overflow".to_string())?;
        i32::try_from(next).map_err(|_| "provider priority exceeds signed 32-bit range".to_string())
    }

    pub async fn create_provider(
        &self,
        mut input: CreateMonoizeProviderInput,
    ) -> Result<MonoizeProvider, String> {
        let db = self.db()?;
        lower_legacy_transform_rules(
            &mut input.transforms,
            &mut input.media_policy,
            &mut input.downstream_wire,
            &mut input.capability_overrides,
        )?;
        validate_provider_policies(Some(&input.media_policy), Some(&input.downstream_wire))?;
        validate_create_provider_input(&input)?;

        let id = generate_short_id();
        let now = Timestamp::now();
        // Resolve before begin_write: the registry lookup uses the read pool,
        // which on single-connection SQLite would deadlock behind our own
        // write transaction.
        let group_ids_json = serialize_provider_group_ids_json(
            &self.resolve_provider_group_ids(&input.group_ids).await?,
        )?;
        let txn = db.begin_write().await.map_err(|e| e.to_string())?;

        let priority = match input.priority {
            Some(v) => v,
            None => self.next_provider_priority(&*txn).await?,
        };

        let transforms_json =
            serde_json::to_string(&input.transforms).map_err(|e| e.to_string())?;
        let extra_fields_whitelist_json = input
            .extra_fields_whitelist
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| e.to_string())?;
        let strip_cross_proto = input.strip_cross_protocol_nested_extra;

        txn.execute_raw(db.stmt(
                r#"INSERT INTO monoize_providers (
                        id, name, max_retries, channel_max_retries,
                        channel_retry_interval_ms, circuit_breaker_enabled,
                        per_model_circuit_break, transforms,
                        honor_rate_limit_override, active_probe_interval_seconds_override,
                        active_probe_success_threshold_override, active_probe_model_override, active_probe_stream_override,
                        request_timeout_ms_override, extra_fields_whitelist,
                        strip_cross_protocol_nested_extra, group_ids,
                        allow_free_when_unpriced_override,
                        allow_free_when_missing_usage_override,
                        enabled, priority, created_at, updated_at,
                        media_policy_json, downstream_wire_json, capability_overrides_json
                   ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $20, $21, $22, $23, $24, $25, $26)"#,
                vec![
                        id.clone().into(),
                        input.name.into(),
                        SeaValue::Int(Some(input.max_retries)),
                        SeaValue::Int(Some(input.channel_max_retries)),
                        SeaValue::Int(Some(input.channel_retry_interval_ms)),
                        SeaValue::Int(Some(if input.circuit_breaker_enabled { 1 } else { 0 })),
                        SeaValue::Int(Some(if input.per_model_circuit_break { 1 } else { 0 })),
                        transforms_json.into(),
                        opt_bool_to_value(input.honor_rate_limit_override),
                        opt_u64_to_value(input.active_probe_interval_seconds_override),
                        opt_u64_to_value(
                            input
                                .active_probe_success_threshold_override
                                .map(|v| v as u64),
                        ),
                        input.active_probe_model_override.into(),
                        opt_bool_to_value(input.active_probe_stream_override),
                        opt_u64_to_value(input.request_timeout_ms_override),
                        extra_fields_whitelist_json.into(),
                        opt_bool_to_value(strip_cross_proto),
                        group_ids_json.into(),
                        opt_bool_to_value(input.allow_free_when_unpriced_override),
                        opt_bool_to_value(input.allow_free_when_missing_usage_override),
                        SeaValue::Int(Some(if input.enabled { 1 } else { 0 })),
                        SeaValue::Int(Some(priority)),
                        crate::timestamps::rfc3339(now).into(),
                        crate::timestamps::rfc3339(now).into(),
                    ]
                    .into_iter()
                    .chain(crate::legacy_transform_migration::encode_policy_columns(
                        &input.media_policy,
                        &input.downstream_wire,
                        &input.capability_overrides,
                    )?)
                    .collect(),
            ))
            .await
            .map_err(|e| e.to_string())?;

        self.apply_channel_delta(&*txn, &id, &[], &mut input.channels)
            .await?;
        let provider = self.read_written_provider(&txn, &id).await?;
        crate::settings::bump_routing_epoch_in_tx(db, &txn).await?;
        txn.commit().await.map_err(|e| e.to_string())?;
        self.invalidate_routing_catalog();
        Ok(provider)
    }

    pub(super) async fn read_written_provider(
        &self,
        txn: &sea_orm::DatabaseTransaction,
        id: &str,
    ) -> Result<MonoizeProvider, String> {
        self.get_provider_on(txn, id)
            .await?
            .ok_or_else(|| "provider not found after write".to_string())
    }

    async fn build_provider_update_assignments(
        &self,
        input: &UpdateMonoizeProviderInput,
    ) -> Result<ProviderUpdateBuilder, String> {
        let mut b = ProviderUpdateBuilder::new();
        if let Some(value) = &input.name {
            b.push("name", value.clone().into());
        }
        b.push_i32("max_retries", input.max_retries);
        b.push_i32("channel_max_retries", input.channel_max_retries);
        b.push_i32("channel_retry_interval_ms", input.channel_retry_interval_ms);
        b.push_bool("circuit_breaker_enabled", input.circuit_breaker_enabled);
        b.push_bool("per_model_circuit_break", input.per_model_circuit_break);
        b.push_json("transforms", &input.transforms)?;
        b.push_json("media_policy_json", &input.media_policy)?;
        b.push_json("downstream_wire_json", &input.downstream_wire)?;
        b.push_json("capability_overrides_json", &input.capability_overrides)?;
        b.push_opt_bool("honor_rate_limit_override", input.honor_rate_limit_override);
        b.push_opt_u64(
            "active_probe_interval_seconds_override",
            input.active_probe_interval_seconds_override,
        );
        b.push_opt_u64(
            "active_probe_success_threshold_override",
            input
                .active_probe_success_threshold_override
                .map(|opt| opt.map(u64::from)),
        );
        if let Some(value) = &input.active_probe_model_override {
            b.push("active_probe_model_override", value.clone().into());
        }
        b.push_opt_bool(
            "active_probe_stream_override",
            input.active_probe_stream_override,
        );
        b.push_opt_u64(
            "request_timeout_ms_override",
            input.request_timeout_ms_override,
        );
        if let Some(value) = &input.extra_fields_whitelist {
            let encoded = value
                .as_ref()
                .map(serde_json::to_string)
                .transpose()
                .map_err(|e| e.to_string())?;
            b.push("extra_fields_whitelist", encoded.into());
        }
        b.push_opt_bool(
            "strip_cross_protocol_nested_extra",
            input.strip_cross_protocol_nested_extra,
        );
        if let Some(value) = &input.group_ids {
            let resolved = self.resolve_provider_group_ids(value).await?;
            b.push(
                "group_ids",
                serialize_provider_group_ids_json(&resolved)?.into(),
            );
        }
        b.push_opt_bool(
            "allow_free_when_unpriced_override",
            input.allow_free_when_unpriced_override,
        );
        b.push_opt_bool(
            "allow_free_when_missing_usage_override",
            input.allow_free_when_missing_usage_override,
        );
        b.push_bool("enabled", input.enabled);
        b.push_i32("priority", input.priority);
        Ok(b)
    }

    /// Return the compared snapshot and the committed state for targeted invalidation.
    pub(crate) async fn update_provider(
        &self,
        id: &str,
        mut input: UpdateMonoizeProviderInput,
    ) -> Result<(MonoizeProvider, MonoizeProvider), String> {
        let db = self.db()?;
        // Provisioning clients can replace a configuration with all-new,
        // credentialed channels. Editing existing identities needs a token.
        if input.expected_updated_at.is_none()
            && input.channels.as_ref().is_some_and(|channels| {
                channels.is_empty() || channels.iter().any(|channel| channel.id.is_some())
            })
        {
            return Err(Self::PROVIDER_CONFLICT.to_string());
        }
        let before = self
            .get_provider(id)
            .await?
            .ok_or_else(|| "provider not found".to_string())?;
        if input
            .expected_updated_at
            .is_some_and(|version| version != before.updated_at)
        {
            return Err(Self::PROVIDER_CONFLICT.to_string());
        }
        lower_legacy_update(
            &mut input.transforms,
            &mut input.media_policy,
            &mut input.downstream_wire,
            &mut input.capability_overrides,
        )?;
        validate_provider_policies(input.media_policy.as_ref(), input.downstream_wire.as_ref())?;
        validate_update_provider_input(&input)?;
        let update = self.build_provider_update_assignments(&input).await?;
        let txn = db.begin_write().await.map_err(|e| e.to_string())?;
        self.write_provider_version(&*txn, id, Some(before.updated_at), update)
            .await?;
        if let Some(channels) = &mut input.channels {
            self.apply_channel_delta(&*txn, id, &before.channels, channels)
                .await?;
        }
        let after = self.read_written_provider(&txn, id).await?;
        crate::settings::bump_routing_epoch_in_tx(db, &txn).await?;
        txn.commit().await.map_err(|e| e.to_string())?;
        self.invalidate_routing_catalog();
        Ok((before, after))
    }

    pub async fn delete_provider(&self, id: &str) -> Result<(), String> {
        let db = self.db()?;
        let txn = db.begin_write().await.map_err(|e| e.to_string())?;
        let result = txn
            .execute_raw(db.stmt(
                "DELETE FROM monoize_providers WHERE id = $1",
                vec![id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;

        if result.rows_affected() == 0 {
            return Err("provider not found".to_string());
        }

        crate::settings::bump_routing_epoch_in_tx(db, &txn).await?;
        txn.commit().await.map_err(|e| e.to_string())?;
        self.invalidate_routing_catalog();
        Ok(())
    }

    pub async fn reorder_providers(
        &self,
        input: ReorderProvidersInput,
    ) -> Result<Option<Timestamp>, String> {
        let db = self.db()?;
        if input.provider_ids.len() > provider_reorder_max_ids() {
            return Err(format!(
                "provider reorder accepts at most {} ids",
                provider_reorder_max_ids()
            ));
        }
        let mut uniq = HashSet::new();
        for id in &input.provider_ids {
            if !uniq.insert(id.clone()) {
                return Err("provider_ids contains duplicates".to_string());
            }
        }

        let txn = db.begin_write().await.map_err(|e| e.to_string())?;
        if db.is_postgres() {
            txn.execute_unprepared("LOCK TABLE monoize_providers IN SHARE ROW EXCLUSIVE MODE")
                .await
                .map_err(|e| e.to_string())?;
        }
        let rows = txn
            .query_all_raw(db.stmt(
                "SELECT id, updated_at FROM monoize_providers ORDER BY id",
                vec![],
            ))
            .await
            .map_err(|e| e.to_string())?;
        let versions = input.expected_updated_at.as_ref();
        let invalid_ids = if versions.is_some() {
            Self::PROVIDER_CONFLICT
        } else {
            "provider_ids must contain all providers exactly once"
        };
        if rows.len() != uniq.len() || versions.is_some_and(|v| v.len() != rows.len()) {
            return Err(invalid_ids.to_string());
        }
        let mut updated_at = Timestamp::now();
        for row in rows {
            let id: String = row.try_get("", "id").map_err(|e| e.to_string())?;
            if !uniq.contains(&id) {
                return Err(invalid_ids.to_string());
            }
            let raw: String = row.try_get("", "updated_at").map_err(|e| e.to_string())?;
            let current = raw.parse::<Timestamp>().map_err(|e| e.to_string())?;
            if versions.is_some_and(|v| v.get(&id) != Some(&current)) {
                return Err(Self::PROVIDER_CONFLICT.to_string());
            }
            updated_at = updated_at.max(next_version(current)?);
        }
        if input.provider_ids.is_empty() {
            txn.commit().await.map_err(|e| e.to_string())?;
            return Ok(None);
        }

        let mut values = Vec::with_capacity(input.provider_ids.len() * 2 + 1);
        let mut cases = Vec::with_capacity(input.provider_ids.len());
        for (priority, id) in input.provider_ids.iter().enumerate() {
            let id_index = values.len() + 1;
            values.push(id.clone().into());
            let priority_index = values.len() + 1;
            values.push(SeaValue::Int(Some(priority as i32)));
            cases.push(format!("WHEN ${id_index} THEN ${priority_index}"));
        }
        let updated_at_index = values.len() + 1;
        values.push(crate::timestamps::rfc3339(updated_at).into());
        txn.execute_raw(db.stmt(
            &format!(
                "UPDATE monoize_providers
                 SET priority = CASE id {} END, updated_at = ${updated_at_index}",
                cases.join(" ")
            ),
            values,
        ))
        .await
        .map_err(|e| e.to_string())?;
        crate::settings::bump_routing_epoch_in_tx(db, &txn).await?;
        txn.commit().await.map_err(|e| e.to_string())?;
        self.invalidate_routing_catalog();
        Ok(Some(updated_at))
    }
}

fn generate_short_id() -> String {
    const CHARSET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let bytes = uuid::Uuid::new_v4().into_bytes();
    (0..8)
        .map(|i| CHARSET[bytes[i] as usize % CHARSET.len()] as char)
        .collect()
}
