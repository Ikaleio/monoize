use sea_orm_migration::prelude::*;

// RL1l (`request-logs.spec.md`): nullable actual model declared by the
// selected upstream response. NULL means the response omitted it or it
// matched the model sent upstream.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        super::columns::add_column_if_missing(
            manager.get_connection(),
            manager.get_database_backend(),
            "request_logs",
            "upstream_response_model",
            "TEXT",
        )
        .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        super::columns::drop_column_if_exists(
            manager.get_connection(),
            manager.get_database_backend(),
            "request_logs",
            "upstream_response_model",
        )
        .await
    }
}
