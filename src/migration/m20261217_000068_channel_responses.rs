use sea_orm::{ConnectionTrait, DbBackend, TransactionTrait};
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("ALTER TABLE monoize_channels ADD COLUMN responses_json TEXT")
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let tx = manager.get_connection().begin().await?;
        // Older binaries reject unknown override fields. Preserve last-match precedence.
        let strip_options = match manager.get_database_backend() {
            DbBackend::Postgres => {
                "UPDATE monoize_channels SET model_overrides_json = (
                    SELECT jsonb_agg(entry - 'responses' ORDER BY ord)::text
                    FROM jsonb_array_elements(model_overrides_json::jsonb)
                        WITH ORDINALITY AS overrides(entry, ord)
                ) WHERE model_overrides_json::jsonb @? '$[*].responses'"
            }
            _ => {
                "UPDATE monoize_channels SET model_overrides_json = (
                    SELECT json_group_array(json_remove(value, '$.responses'))
                    FROM (SELECT value FROM json_each(monoize_channels.model_overrides_json) ORDER BY key)
                ) WHERE EXISTS (
                    SELECT 1 FROM json_each(monoize_channels.model_overrides_json)
                    WHERE json_type(value, '$.responses') IS NOT NULL
                )"
            }
        };
        tx.execute_unprepared(strip_options).await?;
        tx.execute_unprepared("ALTER TABLE monoize_channels DROP COLUMN responses_json")
            .await?;
        tx.commit().await
    }
}
