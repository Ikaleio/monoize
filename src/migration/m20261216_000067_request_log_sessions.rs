use sea_orm::{ConnectionTrait, DbBackend, Statement};
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let backend = manager.get_database_backend();
        let mut statements = vec![
            "ALTER TABLE request_logs ADD COLUMN session_ids_json TEXT",
            "CREATE INDEX IF NOT EXISTS idx_request_logs_request_id ON request_logs(request_id)",
        ];
        if backend == DbBackend::Postgres {
            statements.push("CREATE INDEX idx_log_sessions ON request_logs USING gin ((session_ids_json::jsonb) jsonb_path_ops) WHERE session_ids_json IS NOT NULL");
        } else {
            // SQLite cannot index the elements of a JSON array directly. Logs are append-only.
            statements.extend([
                "CREATE TABLE request_log_sessions (session_id TEXT NOT NULL, log_id TEXT NOT NULL, PRIMARY KEY(session_id,log_id)) WITHOUT ROWID",
                "CREATE TRIGGER request_log_sessions_insert AFTER INSERT ON request_logs WHEN NEW.session_ids_json IS NOT NULL BEGIN
                   INSERT OR IGNORE INTO request_log_sessions SELECT value, NEW.id FROM json_each(NEW.session_ids_json);
                 END",
                "CREATE TRIGGER request_log_sessions_delete AFTER DELETE ON request_logs WHEN OLD.session_ids_json IS NOT NULL BEGIN
                   DELETE FROM request_log_sessions WHERE session_id IN (SELECT value FROM json_each(OLD.session_ids_json)) AND log_id=OLD.id;
                 END",
            ]);
        }
        for sql in statements {
            manager
                .get_connection()
                .execute_raw(Statement::from_string(backend, sql))
                .await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let backend = manager.get_database_backend();
        let mut statements = if backend == DbBackend::Postgres {
            vec!["DROP INDEX idx_log_sessions"]
        } else {
            vec![
                "DROP TRIGGER request_log_sessions_insert",
                "DROP TRIGGER request_log_sessions_delete",
                "DROP TABLE request_log_sessions",
            ]
        };
        statements.extend([
            "DROP INDEX idx_request_logs_request_id",
            "ALTER TABLE request_logs DROP COLUMN session_ids_json",
        ]);
        for sql in statements {
            manager
                .get_connection()
                .execute_raw(Statement::from_string(backend, sql))
                .await?;
        }
        Ok(())
    }
}
