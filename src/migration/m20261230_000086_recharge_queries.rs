use super::columns::{add_column_if_missing, drop_column_if_exists};
use sea_orm::Statement;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

const TABLE: &str = "recharge_orders";

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let backend = manager.get_database_backend();
        let db = manager.get_connection();
        add_column_if_missing(db, backend, TABLE, "next_query_at", "BIGINT").await?;
        db.execute_raw(Statement::from_string(
            backend,
            "CREATE INDEX IF NOT EXISTS idx_recharge_due_queries \
             ON recharge_orders (next_query_at, id) WHERE next_query_at IS NOT NULL \
             AND status IN ('pending', 'expired')",
        ))
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let backend = manager.get_database_backend();
        let db = manager.get_connection();
        db.execute_raw(Statement::from_string(
            backend,
            "DROP INDEX IF EXISTS idx_recharge_due_queries",
        ))
        .await?;
        drop_column_if_exists(db, backend, TABLE, "next_query_at").await
    }
}
