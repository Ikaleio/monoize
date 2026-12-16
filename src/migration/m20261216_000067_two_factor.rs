use sea_orm::ConnectionTrait;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "CREATE TABLE user_two_factor (
                user_id TEXT PRIMARY KEY NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                encrypted_secret TEXT NOT NULL,
                last_step BIGINT,
                recovery_hashes TEXT NOT NULL DEFAULT '[]',
                proof_hash TEXT NOT NULL,
                expires_at BIGINT NOT NULL,
                failures INTEGER NOT NULL DEFAULT 0,
                retry_at BIGINT NOT NULL DEFAULT 0
            )",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("DROP TABLE user_two_factor")
            .await?;
        Ok(())
    }
}
