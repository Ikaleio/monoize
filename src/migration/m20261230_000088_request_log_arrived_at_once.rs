use sea_orm_migration::prelude::*;

// 1 when the upstream sent the whole text of a stream in one go, otherwise null.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        super::columns::add_column_if_missing(
            manager.get_connection(),
            manager.get_database_backend(),
            "request_logs",
            "arrived_at_once",
            "INTEGER",
        )
        .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        super::columns::drop_column_if_exists(
            manager.get_connection(),
            manager.get_database_backend(),
            "request_logs",
            "arrived_at_once",
        )
        .await
    }
}
