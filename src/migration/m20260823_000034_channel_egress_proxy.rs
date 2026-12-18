use sea_orm_migration::prelude::*;

// SC3 (`primary-replica-deployment.spec.md`): per-Channel egress proxy override.
// NULL means follow-global (`MONOIZE_UPSTREAM_PROXY_URL`); a non-empty value is a
// custom http(s) proxy URL validated at the dashboard boundary (CP-INV-14).
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("ALTER TABLE monoize_channels ADD COLUMN proxy_url TEXT")
            .await
            .map(|_| ())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        super::columns::drop_column_if_exists(
            manager.get_connection(),
            manager.get_database_backend(),
            "monoize_channels",
            "proxy_url",
        )
        .await
    }
}
