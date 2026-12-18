use sea_orm::{DbBackend, Statement};
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        let backend = manager.get_database_backend();

        match backend {
            DbBackend::Sqlite => {
                for sql in [
                    "ALTER TABLE api_keys ADD COLUMN sub_account_enabled INTEGER NOT NULL DEFAULT 0",
                    "ALTER TABLE api_keys ADD COLUMN sub_account_balance_nano TEXT NOT NULL DEFAULT '0'",
                    "ALTER TABLE api_keys DROP COLUMN quota_remaining",
                    "ALTER TABLE api_keys DROP COLUMN quota_unlimited",
                ] {
                    conn.execute_raw(Statement::from_string(DbBackend::Sqlite, sql.to_string()))
                        .await?;
                }
            }
            DbBackend::Postgres => {
                for sql in [
                    "ALTER TABLE api_keys ADD COLUMN IF NOT EXISTS sub_account_enabled INTEGER NOT NULL DEFAULT 0",
                    "ALTER TABLE api_keys ADD COLUMN IF NOT EXISTS sub_account_balance_nano TEXT NOT NULL DEFAULT '0'",
                    "ALTER TABLE api_keys DROP COLUMN IF EXISTS quota_remaining",
                    "ALTER TABLE api_keys DROP COLUMN IF EXISTS quota_unlimited",
                ] {
                    conn.execute_raw(Statement::from_string(DbBackend::Postgres, sql.to_string()))
                        .await?;
                }
            }
            _ => {}
        }

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        let backend = manager.get_database_backend();

        match backend {
            DbBackend::Sqlite => {
                for sql in [
                    "ALTER TABLE api_keys ADD COLUMN quota_remaining INTEGER",
                    "ALTER TABLE api_keys ADD COLUMN quota_unlimited INTEGER NOT NULL DEFAULT 1",
                    "ALTER TABLE api_keys DROP COLUMN sub_account_enabled",
                    "ALTER TABLE api_keys DROP COLUMN sub_account_balance_nano",
                ] {
                    conn.execute_raw(Statement::from_string(DbBackend::Sqlite, sql.to_string()))
                        .await?;
                }
            }
            DbBackend::Postgres => {
                for sql in [
                    "ALTER TABLE api_keys ADD COLUMN IF NOT EXISTS quota_remaining INTEGER",
                    "ALTER TABLE api_keys ADD COLUMN IF NOT EXISTS quota_unlimited INTEGER NOT NULL DEFAULT 1",
                    "ALTER TABLE api_keys DROP COLUMN IF EXISTS sub_account_enabled",
                    "ALTER TABLE api_keys DROP COLUMN IF EXISTS sub_account_balance_nano",
                ] {
                    conn.execute_raw(Statement::from_string(DbBackend::Postgres, sql.to_string()))
                        .await?;
                }
            }
            _ => {}
        }

        Ok(())
    }
}
