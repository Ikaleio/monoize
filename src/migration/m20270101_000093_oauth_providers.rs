use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

const CREATE_BINDINGS: &str = "CREATE TABLE IF NOT EXISTS user_oauth_bindings (
    provider TEXT NOT NULL,
    provider_user_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (provider, provider_user_id)
)";

const CREATE_USER_INDEX: &str =
    "CREATE INDEX IF NOT EXISTS user_oauth_bindings_user_idx ON user_oauth_bindings (user_id)";

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let connection = manager.get_connection();
        connection.execute_unprepared(CREATE_BINDINGS).await?;
        connection.execute_unprepared(CREATE_USER_INDEX).await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("DROP TABLE IF EXISTS user_oauth_bindings")
            .await?;
        Ok(())
    }
}
