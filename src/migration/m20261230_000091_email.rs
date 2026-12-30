use super::columns::{add_column_if_missing, drop_column_if_exists};
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

const UP: &[&str] = &[
    "CREATE UNIQUE INDEX IF NOT EXISTS users_verified_email ON users(lower(email)) WHERE email_verified_at IS NOT NULL",
    "CREATE TABLE IF NOT EXISTS email_codes (
        address TEXT NOT NULL,
        purpose TEXT NOT NULL,
        code_hash TEXT NOT NULL,
        attempts INTEGER NOT NULL,
        expires_at TEXT NOT NULL,
        created_at TEXT NOT NULL,
        PRIMARY KEY (address, purpose)
    )",
    "CREATE INDEX IF NOT EXISTS email_codes_expiry ON email_codes(expires_at)",
    "CREATE TABLE IF NOT EXISTS password_resets (
        token_hash TEXT PRIMARY KEY NOT NULL,
        user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        created_by TEXT,
        expires_at TEXT NOT NULL,
        created_at TEXT NOT NULL
    )",
    "CREATE INDEX IF NOT EXISTS password_resets_expiry ON password_resets(expires_at)",
    "CREATE INDEX IF NOT EXISTS password_resets_user ON password_resets(user_id)",
    // One row per send, including requests that replace a code. Hash both rate-limit keys.
    "CREATE TABLE IF NOT EXISTS email_sends (
        address_hash TEXT NOT NULL,
        ip_hash TEXT NOT NULL,
        created_at TEXT NOT NULL
    )",
    "CREATE INDEX IF NOT EXISTS email_sends_address ON email_sends(address_hash, created_at)",
    "CREATE INDEX IF NOT EXISTS email_sends_ip ON email_sends(ip_hash, created_at)",
    "CREATE INDEX IF NOT EXISTS email_sends_created ON email_sends(created_at)",
];

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        add_column_if_missing(
            conn,
            manager.get_database_backend(),
            "users",
            "email_verified_at",
            "TEXT",
        )
        .await?;
        for sql in UP {
            conn.execute_unprepared(sql).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        for sql in [
            "DROP TABLE IF EXISTS email_sends",
            "DROP TABLE IF EXISTS password_resets",
            "DROP TABLE IF EXISTS email_codes",
            "DROP INDEX IF EXISTS users_verified_email",
        ] {
            conn.execute_unprepared(sql).await?;
        }
        drop_column_if_exists(
            conn,
            manager.get_database_backend(),
            "users",
            "email_verified_at",
        )
        .await
    }
}
