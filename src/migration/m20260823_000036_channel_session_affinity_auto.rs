use sea_orm_migration::prelude::*;

// CM-AFF-2 (`channel-management.spec.md`): per-Channel automatic session
// affinity switch. NULL/false means disabled; true enables derived
// `x-session-affinity` values for proxied requests.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        super::columns::add_column_if_missing(
            manager.get_connection(),
            manager.get_database_backend(),
            "monoize_channels",
            "session_affinity_auto",
            "INTEGER",
        )
        .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        super::columns::drop_column_if_exists(
            manager.get_connection(),
            manager.get_database_backend(),
            "monoize_channels",
            "session_affinity_auto",
        )
        .await
    }
}
