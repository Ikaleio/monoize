use super::columns::{add_column_if_missing, drop_column_if_exists};
use sea_orm::Statement;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

const TABLE: &str = "request_capture_records";
const FLAGS: &[&str] = &["abnormal", "pinned"];

const UP: &[&str] = &[
    // Nothing reads the old files any more. Without a row the cleanup deletes them.
    "DELETE FROM request_capture_records",
    "UPDATE api_keys SET request_capture_mode = 'capture-all' \
     WHERE request_capture_mode = 'capture-only-abnormal'",
];

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let backend = manager.get_database_backend();
        let db = manager.get_connection();
        for flag in FLAGS {
            let definition = "BOOLEAN NOT NULL DEFAULT FALSE";
            add_column_if_missing(db, backend, TABLE, flag, definition).await?;
        }
        for sql in UP {
            db.execute_raw(Statement::from_string(backend, (*sql).to_owned()))
                .await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let backend = manager.get_database_backend();
        let db = manager.get_connection();
        for flag in FLAGS {
            drop_column_if_exists(db, backend, TABLE, flag).await?;
        }
        Ok(())
    }
}
