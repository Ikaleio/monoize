use super::*;

impl ModelRegistryStore {
    /// Fetch models.dev and upsert metadata rows (MP-Y10). Metadata rows no
    /// longer carry prices; `price_sheets` is written only by the price sync
    /// engine (`price_sync`).
    pub async fn sync_from_models_dev(
        &self,
        http: &reqwest::Client,
    ) -> Result<ModelMetadataSyncResult, String> {
        let root = crate::price_sync::fetch_models_dev_root(http).await?;
        self.apply_models_dev_metadata(&root).await
    }

    /// Apply one parsed models.dev snapshot to `model_metadata_records`:
    /// delete non-manual rows, then insert one row per canonical model that
    /// appears in the v2 catalog, including unpriced models. Manual rows are kept and
    /// counted as skipped.
    pub async fn apply_models_dev_metadata(
        &self,
        root: &Value,
    ) -> Result<ModelMetadataSyncResult, String> {
        let grouped = group_models_dev_variants(root)?;
        let guard = self.db.write().await;
        let txn = guard.begin().await.map_err(|e| e.to_string())?;
        let result = self.sync_metadata_tx(&txn, &grouped).await?;
        txn.commit().await.map_err(|e| e.to_string())?;
        Ok(result)
    }

    pub(crate) async fn sync_metadata_tx(
        &self,
        txn: &sea_orm::DatabaseTransaction,
        grouped: &[(String, Vec<SyncProviderVariant>)],
    ) -> Result<ModelMetadataSyncResult, String> {
        let db = &self.db;
        let fetched_at = crate::timestamps::rfc3339(Timestamp::now());

        let del_result = txn
            .execute_raw(db.stmt(
                "DELETE FROM model_metadata_records WHERE source != 'manual'",
                vec![],
            ))
            .await
            .map_err(|e| e.to_string())?;
        let deleted = del_result.rows_affected();

        let manual_rows = txn
            .query_all_raw(db.stmt(
                "SELECT model_id FROM model_metadata_records WHERE source = 'manual'",
                vec![],
            ))
            .await
            .map_err(|e| e.to_string())?;
        let manual_ids = manual_rows
            .into_iter()
            .map(|row| {
                row.try_get::<String>("", "model_id")
                    .map_err(|e| e.to_string())
            })
            .collect::<Result<std::collections::HashSet<_>, _>>()?;

        let (metadata_writes, skipped) = prepare_metadata_writes(grouped, &manual_ids);
        self.write_models_dev_metadata(txn, &metadata_writes, &fetched_at)
            .await?;

        let upserted = metadata_writes.len();
        Ok(ModelMetadataSyncResult {
            success: true,
            upserted,
            skipped,
            deleted,
            fetched_at,
        })
    }

    async fn write_models_dev_metadata(
        &self,
        txn: &sea_orm::DatabaseTransaction,
        metadata_writes: &[ModelsDevMetadataWrite],
        fetched_at: &str,
    ) -> Result<(), String> {
        const METADATA_SYNC_CHUNK_SIZE: usize = 100;
        let db = &self.db;
        for chunk in metadata_writes.chunks(METADATA_SYNC_CHUNK_SIZE) {
            let mut values: Vec<sea_orm::Value> = Vec::with_capacity(chunk.len() * 8);
            let mut rows = Vec::with_capacity(chunk.len());
            for row in chunk {
                let start = values.len() + 1;
                values.extend([
                    row.model_name.clone().into(),
                    row.provider_id.clone().into(),
                    row.mode.clone().into(),
                    row.max_input_tokens.into(),
                    row.max_output_tokens.into(),
                    row.max_tokens.into(),
                    row.raw_json.clone().into(),
                    fetched_at.to_string().into(),
                ]);
                let mut placeholders = (start..start + 7)
                    .map(|index| format!("${index}"))
                    .collect::<Vec<_>>();
                placeholders.push("'models_dev'".to_string());
                placeholders.push(format!("${}", start + 7));
                // Placeholder order: 7 data columns, literal source, updated_at.
                rows.push(format!("({})", placeholders.join(", ")));
            }
            txn.execute_raw(db.stmt(
                &format!(
                    "INSERT INTO model_metadata_records
                     (model_id, models_dev_provider, mode, max_input_tokens,
                      max_output_tokens, max_tokens, raw_json, source, updated_at)
                     VALUES {}
                     ON CONFLICT(model_id) DO UPDATE SET
                       models_dev_provider=excluded.models_dev_provider,
                       mode=excluded.mode,
                       max_input_tokens=excluded.max_input_tokens,
                       max_output_tokens=excluded.max_output_tokens,
                       max_tokens=excluded.max_tokens,
                       raw_json=excluded.raw_json,
                       source=excluded.source,
                       updated_at=excluded.updated_at",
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

fn prepare_metadata_writes(
    grouped: &[(String, Vec<SyncProviderVariant>)],
    manual_ids: &std::collections::HashSet<String>,
) -> (Vec<ModelsDevMetadataWrite>, usize) {
    let mut metadata_writes = Vec::new();
    let mut skipped = 0usize;
    for (model_name, variants) in grouped {
        if manual_ids.contains(model_name) {
            skipped += 1;
            continue;
        }

        let winner = official_variant(variants).unwrap_or(&variants[0]);
        let mode = winner.raw["type"].as_str().unwrap_or("chat");

        let mut providers_map = serde_json::Map::new();
        for v in variants {
            providers_map.insert(v.provider_id.clone(), v.raw.clone());
        }
        metadata_writes.push(ModelsDevMetadataWrite {
            model_name: model_name.clone(),
            provider_id: winner.provider_id.clone(),
            mode: mode.to_string(),
            max_input_tokens: winner.max_input_tokens,
            max_output_tokens: winner.max_output_tokens,
            max_tokens: winner.max_tokens,
            raw_json: serde_json::json!({ "providers": providers_map }).to_string(),
        });
    }

    (metadata_writes, skipped)
}

struct ModelsDevMetadataWrite {
    model_name: String,
    provider_id: String,
    mode: String,
    max_input_tokens: Option<i64>,
    max_output_tokens: Option<i64>,
    max_tokens: Option<i64>,
    raw_json: String,
}

pub(crate) type SyncProviderVariant = monoize_core::models_dev::Variant<Value>;

fn same_cost(left: &Value, right: &Value) -> bool {
    left["cost"] == right["cost"]
}

pub(crate) fn group_models_dev_variants(
    root: &Value,
) -> Result<monoize_core::models_dev::Groups<Value>, String> {
    monoize_core::models_dev::group(
        root,
        |model, _| {
            let mut raw = model.clone();
            if let Some(cost) = raw.get_mut("cost") {
                crate::price_sheet::stringify_prices(cost);
            }
            raw
        },
        same_cost,
    )
}

pub(crate) fn official_variant(variants: &[SyncProviderVariant]) -> Option<&SyncProviderVariant> {
    monoize_core::models_dev::official_variant(variants, same_cost)
}
