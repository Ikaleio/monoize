use sea_orm_migration::prelude::*;

// Nullable JSON of how the serving attempt sent its input to a Responses
// upstream: transport, complete or continued input, and reused items.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        super::columns::add_column_if_missing(
            manager.get_connection(),
            manager.get_database_backend(),
            "request_logs",
            "upstream_dispatch_json",
            "TEXT",
        )
        .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        super::columns::drop_column_if_exists(
            manager.get_connection(),
            manager.get_database_backend(),
            "request_logs",
            "upstream_dispatch_json",
        )
        .await
    }
}
