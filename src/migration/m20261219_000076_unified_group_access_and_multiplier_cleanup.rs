use super::columns::{add_column_if_missing, column_exists, drop_column_if_exists};
use sea_orm::{ConnectionTrait, DbBackend};
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

const NEW_USER_ACCESS_COLUMNS: &str =
    "username, password_hash, role, enabled, email, include_public_groups";

const NEW_KEY_ACCESS_COLUMNS: &str = "key, user_id, name, enabled, expires_at, sub_account_enabled,
    model_limits, ip_whitelist, group_routing_mode,
    group_ids, max_multiplier, transforms, model_redirects,
    reasoning_envelope_enabled, request_capture_mode, request_capture_retention, responses_ws_mode";

async fn replace_access_triggers_up(conn: &SchemaManagerConnection<'_>) -> Result<(), DbErr> {
    conn.execute_unprepared(&format!(
        "DROP TRIGGER IF EXISTS monoize_user_access ON users;
         CREATE TRIGGER monoize_user_access AFTER DELETE OR UPDATE OF
             {NEW_USER_ACCESS_COLUMNS}
             ON users FOR EACH STATEMENT EXECUTE FUNCTION monoize_access_changed();
         DROP TRIGGER IF EXISTS monoize_key_access ON api_keys;
         CREATE TRIGGER monoize_key_access AFTER DELETE OR UPDATE OF
             {NEW_KEY_ACCESS_COLUMNS}
             ON api_keys FOR EACH STATEMENT EXECUTE FUNCTION monoize_access_changed();
         DROP TRIGGER IF EXISTS monoize_user_groups_access ON user_groups;
         CREATE TRIGGER monoize_user_groups_access AFTER INSERT OR UPDATE OR DELETE
             ON user_groups FOR EACH STATEMENT EXECUTE FUNCTION monoize_access_changed();
         DROP TRIGGER IF EXISTS monoize_groups_access ON monoize_groups;
         CREATE TRIGGER monoize_groups_access AFTER INSERT OR UPDATE OR DELETE
             ON monoize_groups FOR EACH STATEMENT EXECUTE FUNCTION monoize_access_changed();"
    ))
    .await?;
    Ok(())
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        let backend = manager.get_database_backend();

        conn.execute_unprepared(
            "CREATE TABLE IF NOT EXISTS user_groups (
                user_id TEXT NOT NULL,
                group_id TEXT NOT NULL,
                PRIMARY KEY (user_id, group_id)
            )",
        )
        .await?;
        conn.execute_unprepared(
            "CREATE INDEX IF NOT EXISTS idx_user_groups_group_id ON user_groups (group_id, user_id)",
        )
        .await?;

        add_column_if_missing(
            conn,
            backend,
            "users",
            "include_public_groups",
            "INTEGER NOT NULL DEFAULT 1",
        )
        .await?;
        add_column_if_missing(
            conn,
            backend,
            "api_keys",
            "group_routing_mode",
            "TEXT NOT NULL DEFAULT 'auto'",
        )
        .await?;
        add_column_if_missing(
            conn,
            backend,
            "billing_plans",
            "model_limits",
            "TEXT NOT NULL DEFAULT '[]'",
        )
        .await?;
        add_column_if_missing(
            conn,
            backend,
            "billing_plan_subscriptions",
            "model_limits",
            "TEXT NOT NULL DEFAULT '[]'",
        )
        .await?;

        // Backfill standard users whose legacy group_id points to a private group:
        // preserve access via user_groups and isolate from public groups.
        if column_exists(conn, backend, "users", "group_id").await? {
            conn.execute_unprepared(
                "INSERT INTO user_groups (user_id, group_id)
                 SELECT u.id, u.group_id
                 FROM users u
                 INNER JOIN monoize_groups g ON g.id = u.group_id
                 WHERE u.role = 'user' AND g.user_selectable = 0
                 ON CONFLICT (user_id, group_id) DO NOTHING",
            )
            .await?;
            conn.execute_unprepared(
                "UPDATE users
                 SET include_public_groups = 0
                 WHERE role = 'user'
                   AND EXISTS (
                       SELECT 1 FROM monoize_groups g
                       WHERE g.id = users.group_id AND g.user_selectable = 0
                   )",
            )
            .await?;
        }

        // Backfill API key routing mode from legacy use_user_group.
        if column_exists(conn, backend, "api_keys", "use_user_group").await? {
            conn.execute_unprepared(
                "UPDATE api_keys
                 SET group_routing_mode = CASE
                     WHEN use_user_group = 0 AND TRIM(group_ids) NOT IN ('', '[]') THEN 'custom'
                     ELSE 'auto'
                 END",
            )
            .await?;
            conn.execute_unprepared(
                "UPDATE api_keys SET group_ids = '[]' WHERE group_routing_mode <> 'custom'",
            )
            .await?;
        }

        // Clear stale stored model_limits on keys where model_limits_enabled was false
        // before dropping the boolean column so those keys remain unrestricted.
        if column_exists(conn, backend, "api_keys", "model_limits_enabled").await? {
            conn.execute_unprepared(
                "UPDATE api_keys SET model_limits = '[]' WHERE model_limits_enabled = 0",
            )
            .await?;
        }

        // Replace Postgres triggers before dropping any column referenced by them.
        if backend == DbBackend::Postgres {
            replace_access_triggers_up(conn).await?;
        }

        for (table, column) in [
            ("users", "group_id"),
            ("api_keys", "use_user_group"),
            ("api_keys", "model_limits_enabled"),
            ("api_keys", "request_capture_enabled"),
            ("monoize_groups", "is_default"),
            ("monoize_channel_models", "multiplier"),
            ("billing_plans", "multiplier"),
            ("billing_plan_subscriptions", "multiplier"),
        ] {
            drop_column_if_exists(conn, backend, table, column).await?;
        }

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        let backend = manager.get_database_backend();

        add_column_if_missing(
            conn,
            backend,
            "users",
            "group_id",
            "TEXT NOT NULL DEFAULT ''",
        )
        .await?;
        add_column_if_missing(
            conn,
            backend,
            "api_keys",
            "use_user_group",
            "INTEGER NOT NULL DEFAULT 1",
        )
        .await?;
        add_column_if_missing(
            conn,
            backend,
            "api_keys",
            "model_limits_enabled",
            "INTEGER NOT NULL DEFAULT 0",
        )
        .await?;
        add_column_if_missing(
            conn,
            backend,
            "api_keys",
            "request_capture_enabled",
            "INTEGER NOT NULL DEFAULT 0",
        )
        .await?;
        add_column_if_missing(
            conn,
            backend,
            "monoize_groups",
            "is_default",
            "INTEGER NOT NULL DEFAULT 0",
        )
        .await?;
        add_column_if_missing(
            conn,
            backend,
            "monoize_channel_models",
            "multiplier",
            "TEXT NOT NULL DEFAULT '1'",
        )
        .await?;
        add_column_if_missing(
            conn,
            backend,
            "billing_plans",
            "multiplier",
            "TEXT NOT NULL DEFAULT '1'",
        )
        .await?;
        add_column_if_missing(
            conn,
            backend,
            "billing_plan_subscriptions",
            "multiplier",
            "TEXT NOT NULL DEFAULT '1'",
        )
        .await?;

        if backend == DbBackend::Postgres {
            conn.execute_unprepared(
                "DROP TRIGGER IF EXISTS monoize_groups_access ON monoize_groups;
                 DROP TRIGGER IF EXISTS monoize_user_groups_access ON user_groups;
                 DROP TRIGGER IF EXISTS monoize_user_access ON users;
                 CREATE TRIGGER monoize_user_access AFTER DELETE OR UPDATE OF
                     username, password_hash, role, enabled, email, group_id ON users
                     FOR EACH STATEMENT EXECUTE FUNCTION monoize_access_changed();
                 DROP TRIGGER IF EXISTS monoize_key_access ON api_keys;
                 CREATE TRIGGER monoize_key_access AFTER DELETE OR UPDATE OF
                     key, user_id, name, enabled, expires_at, sub_account_enabled,
                     model_limits_enabled, model_limits, ip_whitelist, use_user_group,
                     group_ids, max_multiplier, transforms, model_redirects,
                     reasoning_envelope_enabled, request_capture_mode, request_capture_retention,
                     responses_ws_mode
                     ON api_keys FOR EACH STATEMENT EXECUTE FUNCTION monoize_access_changed();",
            )
            .await?;
        }

        for (table, column) in [
            ("users", "include_public_groups"),
            ("api_keys", "group_routing_mode"),
            ("billing_plans", "model_limits"),
            ("billing_plan_subscriptions", "model_limits"),
        ] {
            drop_column_if_exists(conn, backend, table, column).await?;
        }
        conn.execute_unprepared("DROP TABLE IF EXISTS user_groups")
            .await?;
        Ok(())
    }
}
