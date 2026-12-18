use sea_orm::{ConnectionTrait, DbBackend};
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        // Never silently pick an owner for a duplicate credential. Create the
        // constraint first so a failed upgrade leaves the lookup index intact.
        conn.execute_unprepared(
            "CREATE UNIQUE INDEX IF NOT EXISTS uq_api_keys_key ON api_keys (key)",
        )
        .await?;
        conn.execute_unprepared("DROP INDEX IF EXISTS idx_api_keys_key")
            .await?;
        let sql = match manager.get_database_backend() {
            DbBackend::Postgres => {
                "CREATE INDEX IF NOT EXISTS idx_logs_user_charge ON request_logs (user_id) INCLUDE (charge_nano_usd)"
            }
            _ => {
                "CREATE INDEX IF NOT EXISTS idx_logs_user_charge ON request_logs (user_id, charge_nano_usd)"
            }
        };
        conn.execute_unprepared(sql).await?;
        conn.execute_unprepared("CREATE INDEX IF NOT EXISTS idx_billing_ledger_created_at ON billing_ledger (created_at, id)").await?;
        if manager.get_database_backend() == DbBackend::Postgres {
            // Replica access snapshots share this transactionally published
            // epoch. High-rate billing and last-use updates are not ACL changes.
            conn.execute_unprepared(r#"
                CREATE OR REPLACE FUNCTION monoize_access_changed() RETURNS trigger
                LANGUAGE plpgsql AS $$ BEGIN
                    INSERT INTO state_records (tenant_id, kind, id, value)
                    VALUES ('monoize', 'config_epoch', 'access', '1')
                    ON CONFLICT (tenant_id, kind, id) DO UPDATE
                    SET value = (state_records.value::bigint + 1)::text;
                    RETURN NULL;
                END; $$;
                CREATE TRIGGER monoize_user_access AFTER DELETE OR UPDATE OF
                    username, password_hash, role, enabled, email, group_id ON users
                    FOR EACH STATEMENT EXECUTE FUNCTION monoize_access_changed();
                CREATE TRIGGER monoize_key_access AFTER DELETE OR UPDATE OF
                    key, user_id, name, enabled, expires_at, sub_account_enabled,
                    model_limits_enabled, model_limits, ip_whitelist, use_user_group,
                    group_ids, max_multiplier, transforms, model_redirects,
                    reasoning_envelope_enabled, request_capture_mode, request_capture_retention
                    ON api_keys FOR EACH STATEMENT EXECUTE FUNCTION monoize_access_changed();
                CREATE TRIGGER monoize_subscription_access AFTER INSERT OR UPDATE OR DELETE
                    ON billing_plan_subscriptions FOR EACH STATEMENT EXECUTE FUNCTION monoize_access_changed();
            "#).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        if manager.get_database_backend() == DbBackend::Postgres {
            conn.execute_unprepared("
                DROP TRIGGER IF EXISTS monoize_subscription_access ON billing_plan_subscriptions;
                DROP TRIGGER IF EXISTS monoize_key_access ON api_keys;
                DROP TRIGGER IF EXISTS monoize_user_access ON users;
                DROP FUNCTION IF EXISTS monoize_access_changed();
                DELETE FROM state_records WHERE tenant_id = 'monoize' AND kind = 'config_epoch' AND id = 'access';
            ").await?;
        }
        conn.execute_unprepared("DROP INDEX IF EXISTS idx_logs_user_charge")
            .await?;
        conn.execute_unprepared("DROP INDEX IF EXISTS idx_billing_ledger_created_at")
            .await?;
        conn.execute_unprepared("CREATE INDEX IF NOT EXISTS idx_api_keys_key ON api_keys (key)")
            .await?;
        conn.execute_unprepared("DROP INDEX IF EXISTS uq_api_keys_key")
            .await?;
        Ok(())
    }
}
