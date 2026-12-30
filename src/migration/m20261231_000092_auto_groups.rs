use super::columns::{add_column_if_missing, drop_column_if_exists};
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

const TABLE: &str = "monoize_groups";
const COLUMN: &str = "auto_position";

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let connection = manager.get_connection();
        let backend = manager.get_database_backend();
        add_column_if_missing(connection, backend, TABLE, COLUMN, "INTEGER").await?;
        // Automatic routing used to try every group in registry order.
        connection
            .execute_unprepared("UPDATE monoize_groups SET auto_position = sort_order")
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let backend = manager.get_database_backend();
        drop_column_if_exists(manager.get_connection(), backend, TABLE, COLUMN).await
    }
}
