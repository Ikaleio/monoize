use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared("ALTER TABLE monoize_channels ADD COLUMN allow_unpriced_server_tools INTEGER NOT NULL DEFAULT 0").await.map(|_| ())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        super::columns::drop_column_if_exists(
            manager.get_connection(),
            manager.get_database_backend(),
            "monoize_channels",
            "allow_unpriced_server_tools",
        )
        .await
    }
}
