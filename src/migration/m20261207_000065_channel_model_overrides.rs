use sea_orm::{ConnectionTrait, DbBackend, Statement, TransactionTrait};
use sea_orm_migration::prelude::*;
use serde_json::{Map, Value, json};

#[derive(DeriveMigrationName)]
pub struct Migration;

const DIALECT_FIELDS: &[&str] = &[
    "stream_options_include_usage",
    "max_tokens_field",
    "chat_reasoning_details",
    "supports_explicit_cache_breakpoints",
    "sampling",
];

fn invalid_json(id: &str, column: &str, error: serde_json::Error) -> DbErr {
    DbErr::Custom(format!("row {id} invalid {column} JSON: {error}"))
}

fn encode(value: &impl serde::Serialize) -> Result<String, DbErr> {
    serde_json::to_string(value).map_err(|error| DbErr::Custom(error.to_string()))
}

async fn update_json(
    conn: &impl ConnectionTrait,
    table: &str,
    column: &str,
    id: &str,
    json: String,
) -> Result<(), DbErr> {
    let backend = conn.get_database_backend();
    let (value, key) = match backend {
        DbBackend::Postgres => ("$1", "$2"),
        _ => ("?", "?"),
    };
    conn.execute_raw(Statement::from_sql_and_values(
        backend,
        format!("UPDATE {table} SET {column} = {value} WHERE id = {key}"),
        [json.into(), id.into()],
    ))
    .await?;
    Ok(())
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let tx = manager.get_connection().begin().await?;
        tx.execute_unprepared(
            "ALTER TABLE monoize_channels ADD COLUMN model_overrides_json TEXT NOT NULL DEFAULT '[]'",
        )
        .await?;
        let rows = tx
            .query_all_raw(Statement::from_string(
                manager.get_database_backend(),
                "SELECT c.id, c.provider_id, c.dialect_capabilities_json, p.api_type_overrides
             FROM monoize_channels c JOIN monoize_providers p ON p.id = c.provider_id
             WHERE c.dialect_capabilities_json IS NOT NULL OR p.api_type_overrides <> '[]'",
            ))
            .await?;
        for row in rows {
            let id: String = row.try_get("", "id")?;
            let provider_id: String = row.try_get("", "provider_id")?;
            let raw_overrides: String = row.try_get("", "api_type_overrides")?;
            let dialect: Option<String> = row.try_get("", "dialect_capabilities_json")?;
            let overrides: Vec<Value> = serde_json::from_str(&raw_overrides)
                .map_err(|error| invalid_json(&provider_id, "api_type_overrides", error))?;
            let mut entries = Vec::with_capacity(overrides.len() + usize::from(dialect.is_some()));
            if let Some(raw) = dialect {
                let patch: Map<String, Value> = serde_json::from_str(&raw)
                    .map_err(|error| invalid_json(&id, "dialect_capabilities_json", error))?;
                entries.push(json!({ "capabilities": patch }));
            }
            // Reverse the old first-match order to preserve precedence under last-match wins.
            entries.extend(overrides.into_iter().rev());
            update_json(
                &tx,
                "monoize_channels",
                "model_overrides_json",
                &id,
                encode(&entries)?,
            )
            .await?;
        }
        tx.execute_unprepared("ALTER TABLE monoize_channels DROP COLUMN dialect_capabilities_json")
            .await?;
        tx.execute_unprepared("ALTER TABLE monoize_providers DROP COLUMN api_type_overrides")
            .await?;
        tx.commit().await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let tx = manager.get_connection().begin().await?;
        tx.execute_unprepared(
            "ALTER TABLE monoize_providers ADD COLUMN api_type_overrides TEXT NOT NULL DEFAULT '[]'",
        ).await?;
        tx.execute_unprepared(
            "ALTER TABLE monoize_channels ADD COLUMN dialect_capabilities_json TEXT NULL",
        )
        .await?;
        let rows = tx
            .query_all_raw(Statement::from_string(
                manager.get_database_backend(),
                "SELECT id, provider_id, model_overrides_json FROM monoize_channels
             ORDER BY provider_id, created_at, id",
            ))
            .await?;
        let mut previous_provider: Option<String> = None;
        for row in rows {
            let id: String = row.try_get("", "id")?;
            let provider_id: String = row.try_get("", "provider_id")?;
            let raw: String = row.try_get("", "model_overrides_json")?;
            let entries: Vec<Map<String, Value>> = serde_json::from_str(&raw)
                .map_err(|error| invalid_json(&id, "model_overrides_json", error))?;
            if let Some(patch) = entries.iter().find_map(|entry| {
                if entry.get("pattern").is_none_or(Value::is_null) {
                    entry.get("capabilities").and_then(Value::as_object)
                } else {
                    None
                }
            }) {
                let dialect = patch
                    .iter()
                    .filter(|(key, _)| DIALECT_FIELDS.contains(&key.as_str()))
                    .collect::<std::collections::BTreeMap<_, _>>();
                if !dialect.is_empty() {
                    update_json(
                        &tx,
                        "monoize_channels",
                        "dialect_capabilities_json",
                        &id,
                        encode(&dialect)?,
                    )
                    .await?;
                }
            }
            if previous_provider.as_ref() != Some(&provider_id) {
                let overrides = entries
                    .into_iter()
                    .rev()
                    .filter(|entry| {
                        entry.get("pattern").is_some_and(Value::is_string)
                            && entry.get("api_type").is_some_and(Value::is_string)
                    })
                    .map(|mut entry| {
                        entry.remove("capabilities");
                        entry
                    })
                    .collect::<Vec<_>>();
                if !overrides.is_empty() {
                    update_json(
                        &tx,
                        "monoize_providers",
                        "api_type_overrides",
                        &provider_id,
                        encode(&overrides)?,
                    )
                    .await?;
                }
                previous_provider = Some(provider_id);
            }
        }
        tx.execute_unprepared("ALTER TABLE monoize_channels DROP COLUMN model_overrides_json")
            .await?;
        tx.commit().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::DbPool;
    use crate::migration::Migrator;
    use crate::provider_store::MonoizeRoutingStore;
    use monoize_core::monoize_routing::MonoizeProviderType;

    #[tokio::test]
    async fn model_override_migration_preserves_precedence_and_dialect() {
        let pool = DbPool::connect("sqlite::memory:").await.unwrap();
        let db = pool.read();
        const BEFORE_OVERRIDES: u32 = 64;
        Migrator::up(db, Some(BEFORE_OVERRIDES)).await.unwrap();
        let legacy_overrides = json!([
            {"pattern":"gpt-image-*", "api_type":"openai_image"},
            {"pattern":"gpt-*", "api_type":"responses"}
        ]);
        let legacy_dialect = json!({"stream_options_include_usage":false});
        let stamp = "2026-12-06T00:00:00Z";
        db.execute_raw(Statement::from_sql_and_values(
            db.get_database_backend(),
            "INSERT INTO monoize_providers (id, name, api_type_overrides, created_at, updated_at)
             VALUES ('p', 'Provider', ?, ?, ?)",
            [
                legacy_overrides.to_string().into(),
                stamp.into(),
                stamp.into(),
            ],
        ))
        .await
        .unwrap();
        db.execute_raw(Statement::from_sql_and_values(
            db.get_database_backend(),
            "INSERT INTO monoize_channels (id, provider_id, name, provider_type, base_url, api_key, dialect_capabilities_json, created_at, updated_at)
             VALUES ('c', 'p', 'Channel', 'chat_completion', 'https://example.test', 'test', ?, ?, ?)",
            [legacy_dialect.to_string().into(), stamp.into(), stamp.into()],
        )).await.unwrap();

        // The routing store reads the current Channel schema, including subsequent columns.
        Migrator::up(db, None).await.unwrap();
        let manager = SchemaManager::new(db);
        assert!(
            !manager
                .has_column("monoize_providers", "api_type_overrides")
                .await
                .unwrap()
        );
        assert!(
            !manager
                .has_column("monoize_channels", "dialect_capabilities_json")
                .await
                .unwrap()
        );
        let store = MonoizeRoutingStore::new_read_only(pool.clone())
            .await
            .unwrap();
        let provider = store.get_provider("p").await.unwrap().unwrap();
        let channel = &provider.channels[0];
        assert_eq!(
            channel.effective_api_type("gpt-image-2").0,
            MonoizeProviderType::OpenaiImage
        );
        assert_eq!(
            channel.effective_api_type("gpt-6").0,
            MonoizeProviderType::Responses
        );
        assert_eq!(
            serde_json::to_value(&channel.model_overrides[0]).unwrap(),
            json!({"capabilities": legacy_dialect})
        );

        let steps = Migrator::migrations().len() as u32 - BEFORE_OVERRIDES;
        Migrator::down(db, Some(steps)).await.unwrap();
        assert!(
            !manager
                .has_column("monoize_channels", "model_overrides_json")
                .await
                .unwrap()
        );
        let restored = db
            .query_one_raw(Statement::from_string(
                db.get_database_backend(),
                "SELECT p.api_type_overrides, c.dialect_capabilities_json FROM monoize_channels c
             JOIN monoize_providers p ON p.id = c.provider_id WHERE c.id = 'c'",
            ))
            .await
            .unwrap()
            .unwrap();
        for (column, expected) in [
            ("api_type_overrides", legacy_overrides),
            ("dialect_capabilities_json", legacy_dialect),
        ] {
            let raw: String = restored.try_get("", column).unwrap();
            assert_eq!(serde_json::from_str::<Value>(&raw).unwrap(), expected);
        }
    }
}
