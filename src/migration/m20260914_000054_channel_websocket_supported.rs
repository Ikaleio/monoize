use sea_orm_migration::prelude::*;

// WS2e (`unified_responses_proxy.spec.md`): nullable Channel memory for
// Responses upstream WebSocket support. NULL means unknown.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        super::columns::add_column_if_missing(
            manager.get_connection(),
            manager.get_database_backend(),
            "monoize_channels",
            "websocket_supported",
            "INTEGER",
        )
        .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        super::columns::drop_column_if_exists(
            manager.get_connection(),
            manager.get_database_backend(),
            "monoize_channels",
            "websocket_supported",
        )
        .await
    }
}
