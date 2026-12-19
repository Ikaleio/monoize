use super::columns::{add_column_if_missing, drop_column_if_exists};
use sea_orm::{ConnectionTrait, DbBackend};
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

const KEY_ACCESS_COLUMNS: &str = "key, user_id, name, enabled, expires_at, sub_account_enabled,
    model_limits_enabled, model_limits, ip_whitelist, use_user_group,
    group_ids, max_multiplier, transforms, model_redirects,
    reasoning_envelope_enabled, request_capture_mode, request_capture_retention";

/// Replaces the replica access-epoch trigger created by `m20261218_000073_hot_path_indexes`.
/// A Postgres trigger cannot gain columns in place, and a column listed in it cannot be dropped.
async fn replace_key_access_trigger(
    conn: &SchemaManagerConnection<'_>,
    extra_columns: &str,
) -> Result<(), DbErr> {
    conn.execute_unprepared(&format!(
        "DROP TRIGGER IF EXISTS monoize_key_access ON api_keys;
         CREATE TRIGGER monoize_key_access AFTER DELETE OR UPDATE OF
             {KEY_ACCESS_COLUMNS}{extra_columns}
             ON api_keys FOR EACH STATEMENT EXECUTE FUNCTION monoize_access_changed();"
    ))
    .await?;
    Ok(())
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        let backend = manager.get_database_backend();
        add_column_if_missing(
            conn,
            backend,
            "api_keys",
            "responses_ws_mode",
            "TEXT NOT NULL DEFAULT 'auto'",
        )
        .await?;
        if backend == DbBackend::Postgres {
            replace_key_access_trigger(conn, ", responses_ws_mode").await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        let backend = manager.get_database_backend();
        if backend == DbBackend::Postgres {
            replace_key_access_trigger(conn, "").await?;
        }
        drop_column_if_exists(conn, backend, "api_keys", "responses_ws_mode").await
    }
}
