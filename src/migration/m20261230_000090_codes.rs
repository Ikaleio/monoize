use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

const UP: &[&str] = &[
    "CREATE TABLE IF NOT EXISTS invite_codes (
        id TEXT PRIMARY KEY NOT NULL,
        code TEXT NOT NULL UNIQUE,
        note TEXT NOT NULL DEFAULT '',
        max_uses BIGINT,
        used_count BIGINT NOT NULL DEFAULT 0,
        expires_at TEXT,
        credit_nano_usd TEXT NOT NULL DEFAULT '0',
        plan_id TEXT,
        plan_duration_seconds BIGINT,
        group_ids TEXT NOT NULL DEFAULT '[]',
        enabled INTEGER NOT NULL DEFAULT 1,
        created_by TEXT NOT NULL,
        created_at TEXT NOT NULL,
        CHECK (used_count >= 0 AND (max_uses IS NULL OR (max_uses > 0 AND used_count <= max_uses))),
        CHECK ((plan_id IS NULL AND plan_duration_seconds IS NULL) OR (plan_id IS NOT NULL AND plan_duration_seconds > 0))
    )",
    "CREATE TABLE IF NOT EXISTS invite_code_uses (
        invite_id TEXT NOT NULL REFERENCES invite_codes(id) ON DELETE CASCADE,
        user_id TEXT NOT NULL,
        username TEXT NOT NULL,
        created_at TEXT NOT NULL,
        PRIMARY KEY (invite_id, user_id)
    )",
    "CREATE TABLE IF NOT EXISTS redemption_codes (
        id TEXT PRIMARY KEY NOT NULL,
        batch_id TEXT NOT NULL,
        code TEXT NOT NULL UNIQUE,
        note TEXT NOT NULL DEFAULT '',
        max_users BIGINT NOT NULL DEFAULT 1,
        used_count BIGINT NOT NULL DEFAULT 0,
        expires_at TEXT,
        credit_nano_usd TEXT NOT NULL DEFAULT '0',
        plan_id TEXT,
        plan_duration_seconds BIGINT,
        enabled INTEGER NOT NULL DEFAULT 1,
        created_by TEXT NOT NULL,
        created_at TEXT NOT NULL,
        CHECK (used_count >= 0 AND max_users > 0 AND used_count <= max_users),
        CHECK (credit_nano_usd <> '0' OR plan_id IS NOT NULL),
        CHECK ((plan_id IS NULL AND plan_duration_seconds IS NULL) OR (plan_id IS NOT NULL AND plan_duration_seconds > 0))
    )",
    "CREATE TABLE IF NOT EXISTS redemption_code_uses (
        code_id TEXT NOT NULL REFERENCES redemption_codes(id) ON DELETE CASCADE,
        user_id TEXT NOT NULL,
        username TEXT NOT NULL,
        created_at TEXT NOT NULL,
        PRIMARY KEY (code_id, user_id)
    )",
    // An undashed input must never resolve to two different grants.
    "CREATE UNIQUE INDEX IF NOT EXISTS invite_codes_compact ON invite_codes (replace(code, '-', ''))",
    "CREATE UNIQUE INDEX IF NOT EXISTS redemption_codes_compact ON redemption_codes (replace(code, '-', ''))",
    "CREATE INDEX IF NOT EXISTS invite_codes_plan ON invite_codes (plan_id)",
    "CREATE INDEX IF NOT EXISTS redemption_codes_plan ON redemption_codes (plan_id)",
    "CREATE INDEX IF NOT EXISTS invite_codes_created ON invite_codes (created_at, id)",
    "CREATE INDEX IF NOT EXISTS redemption_codes_created ON redemption_codes (created_at, id)",
    "CREATE INDEX IF NOT EXISTS redemption_codes_batch ON redemption_codes (batch_id, id)",
    // Keep the old row intact: a rolled-back binary defaults to open if it is missing.
    "INSERT INTO system_settings (key, value, updated_at)
        SELECT 'registration_mode', CASE WHEN value = 'true' THEN 'open' ELSE 'closed' END, updated_at
        FROM system_settings WHERE key = 'registration_enabled'
        ON CONFLICT (key) DO NOTHING",
];

const DOWN: &[&str] = &[
    "DELETE FROM system_settings WHERE key = 'registration_mode'",
    "DROP TABLE IF EXISTS redemption_code_uses",
    "DROP TABLE IF EXISTS invite_code_uses",
    "DROP TABLE IF EXISTS redemption_codes",
    "DROP TABLE IF EXISTS invite_codes",
];

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for sql in UP {
            manager.get_connection().execute_unprepared(sql).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for sql in DOWN {
            manager.get_connection().execute_unprepared(sql).await?;
        }
        Ok(())
    }
}
