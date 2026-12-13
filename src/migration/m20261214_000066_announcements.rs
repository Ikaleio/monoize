use sea_orm::{ConnectionTrait, TransactionTrait};
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let tx = manager.get_connection().begin().await?;
        for sql in [
            "CREATE TABLE announcements (
                id TEXT PRIMARY KEY NOT NULL,
                revision BIGINT NOT NULL DEFAULT 1,
                title TEXT NOT NULL,
                content TEXT NOT NULL,
                publish_at_ms BIGINT NOT NULL,
                expires_at_ms BIGINT CHECK (expires_at_ms > publish_at_ms),
                site_wide INTEGER NOT NULL CHECK (site_wide IN (0, 1))
            )",
            "CREATE INDEX idx_announcements_publish ON announcements (publish_at_ms, id)",
            "CREATE TABLE announcement_groups (
                group_id TEXT NOT NULL REFERENCES monoize_groups(id) ON DELETE CASCADE,
                announcement_id TEXT NOT NULL REFERENCES announcements(id) ON DELETE CASCADE,
                PRIMARY KEY (group_id, announcement_id)
            )",
            "CREATE TABLE announcement_users (
                user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                announcement_id TEXT NOT NULL REFERENCES announcements(id) ON DELETE CASCADE,
                PRIMARY KEY (user_id, announcement_id)
            )",
            "CREATE TABLE announcement_ack (
                revision BIGINT NOT NULL DEFAULT 1,
                user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                announcement_id TEXT NOT NULL REFERENCES announcements(id) ON DELETE CASCADE,
                PRIMARY KEY (user_id, announcement_id)
            )",
            "CREATE INDEX idx_announcement_groups ON announcement_groups (announcement_id)",
            "CREATE INDEX idx_announcement_users ON announcement_users (announcement_id)",
            "CREATE INDEX idx_announcement_ack ON announcement_ack (announcement_id)",
        ] {
            tx.execute_unprepared(sql).await?;
        }
        tx.commit().await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let tx = manager.get_connection().begin().await?;
        for sql in [
            "DROP TABLE announcement_ack",
            "DROP TABLE announcement_users",
            "DROP TABLE announcement_groups",
            "DROP TABLE announcements",
        ] {
            tx.execute_unprepared(sql).await?;
        }
        tx.commit().await
    }
}
