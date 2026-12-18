use sea_orm::{ConnectionTrait, Statement, TransactionTrait};
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let legacy = manager.has_table("model_registry_records").await?;
        let ordered = manager
            .has_column("monoize_channels", "channel_position")
            .await?;
        let tx = manager.get_connection().begin().await?;
        if legacy {
            // One logical model can have different capabilities per provider.
            // Renaming first preserves even undecodable JSON and prevents an
            // old writer inserting between the emptiness check and DROP.
            tx.execute_unprepared(
                "ALTER TABLE model_registry_records RENAME TO archived_model_registry_records",
            )
            .await?;
            let record = tx
                .query_one_raw(Statement::from_string(
                    tx.get_database_backend(),
                    "SELECT 1 FROM archived_model_registry_records LIMIT 1",
                ))
                .await?;
            if record.is_none() {
                tx.execute_unprepared("DROP TABLE archived_model_registry_records")
                    .await?;
            }
        }
        if !ordered {
            // Delta writes no longer recreate siblings. Preserve their current
            // display order without using creation timestamps as positions.
            tx.execute_unprepared(
                "ALTER TABLE monoize_channels ADD COLUMN channel_position INTEGER NOT NULL DEFAULT 0",
            )
            .await?;
            tx.execute_unprepared(
                "WITH positions AS (
                    SELECT id, ROW_NUMBER() OVER (PARTITION BY provider_id ORDER BY created_at, id) - 1 AS pos
                    FROM monoize_channels
                 ) UPDATE monoize_channels SET channel_position = (
                     SELECT pos FROM positions WHERE positions.id = monoize_channels.id
                 )",
            )
            .await?;
        }
        tx.commit().await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let archived = manager.has_table("archived_model_registry_records").await?;
        let ordered = manager
            .has_column("monoize_channels", "channel_position")
            .await?;
        let tx = manager.get_connection().begin().await?;
        if archived {
            tx.execute_unprepared(
                "ALTER TABLE archived_model_registry_records RENAME TO model_registry_records",
            )
            .await?;
        } else {
            tx.execute_unprepared(
                "CREATE TABLE IF NOT EXISTS model_registry_records (
                    id TEXT NOT NULL PRIMARY KEY, logical_model TEXT NOT NULL,
                    provider_id TEXT NOT NULL, upstream_model TEXT NOT NULL,
                    capabilities_json TEXT NOT NULL, enabled INTEGER NOT NULL DEFAULT 1,
                    priority INTEGER NOT NULL DEFAULT 0, created_at TEXT NOT NULL, updated_at TEXT NOT NULL
                 )",
            )
            .await?;
            tx.execute_unprepared(
                "CREATE UNIQUE INDEX IF NOT EXISTS uq_mrr_logical_model_provider_id
                 ON model_registry_records (logical_model, provider_id)",
            )
            .await?;
        }
        if ordered {
            tx.execute_unprepared("ALTER TABLE monoize_channels DROP COLUMN channel_position")
                .await?;
        }
        tx.commit().await
    }
}
