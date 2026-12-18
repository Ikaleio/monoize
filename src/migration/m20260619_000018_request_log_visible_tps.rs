use super::columns::add_column_if_missing;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        let backend = manager.get_database_backend();
        for (column, definition) in [
            ("first_visible_output_ms", "INTEGER"),
            ("last_visible_output_ms", "INTEGER"),
            ("visible_generation_ms", "INTEGER"),
            ("visible_output_tokens", "INTEGER"),
            ("tps_mode", "TEXT"),
        ] {
            add_column_if_missing(conn, backend, "request_logs", column, definition).await?;
        }
        Ok(())
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}
