use sea_orm_migration::prelude::*;

// CM-AFF-2 diagnostics (`channel-management.spec.md`, RL-series
// `request-logs.spec.md`): persist the derived per-request
// `x-session-affinity` value when automatic session affinity produced one,
// so operators can distinguish client-side head drift from upstream
// instance churn when cache hit rates drop.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("ALTER TABLE request_logs ADD COLUMN session_affinity_value TEXT")
            .await
            .map(|_| ())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        super::columns::drop_column_if_exists(
            manager.get_connection(),
            manager.get_database_backend(),
            "request_logs",
            "session_affinity_value",
        )
        .await
    }
}
