use sea_orm_migration::prelude::*;

// CP-INV-15 (`channel-management.spec.md`): per-Channel static upstream header map.
// NULL means "no extra headers"; a non-empty value is canonical JSON
// (`{ "Header-Name": "value", ... }`) validated at the dashboard boundary.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("ALTER TABLE monoize_channels ADD COLUMN extra_headers TEXT")
            .await
            .map(|_| ())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        super::columns::drop_column_if_exists(
            manager.get_connection(),
            manager.get_database_backend(),
            "monoize_channels",
            "extra_headers",
        )
        .await
    }
}
