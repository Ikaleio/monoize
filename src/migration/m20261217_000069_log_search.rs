use sea_orm::{ConnectionTrait, DbBackend};
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

const COUNTS: [&str; 7] = [
    "input_tokens",
    "output_tokens",
    "cache_read_tokens",
    "cache_creation_tokens",
    "reasoning_tokens",
    "input_tokens + output_tokens",
    "CASE WHEN input_tokens IS NOT NULL THEN CASE WHEN input_tokens > COALESCE(cache_read_tokens,0) + COALESCE(cache_creation_tokens,0) THEN input_tokens - COALESCE(cache_read_tokens,0) - COALESCE(cache_creation_tokens,0) ELSE 0 END END",
];

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        if manager.get_database_backend() == DbBackend::Postgres {
            db.execute_unprepared(&format!("CREATE INDEX IF NOT EXISTS idx_logs_counts ON request_logs USING gin ((ARRAY[{}]))",COUNTS.join(","))).await?;
            // Managed PostgreSQL can restrict optional extensions. The same
            // predicates remain correct without the acceleration.
            db.execute_unprepared(r#"DO $$
            BEGIN
                IF EXISTS (SELECT FROM pg_available_extensions WHERE name='pg_trgm') THEN
                    CREATE EXTENSION IF NOT EXISTS pg_trgm;
                    CREATE INDEX IF NOT EXISTS idx_logs_text ON request_logs USING gin
                        ((lower((coalesce(model,'')||chr(1)||coalesce(upstream_model,'')||chr(1)||coalesce(request_id,'')||chr(1)||coalesce(request_ip,'')) COLLATE "C")) gin_trgm_ops);
                    CREATE INDEX IF NOT EXISTS idx_logs_model_text ON request_logs USING gin ((lower(model COLLATE "C")) gin_trgm_ops);
                END IF;
            EXCEPTION WHEN insufficient_privilege THEN
                RAISE WARNING 'pg_trgm unavailable, falling back to text scans';
            END $$"#).await?;
            // PostgreSQL needs element frequencies to distinguish a zero count
            // matching most rows from a rare count that requires an index scan.
            db.execute_unprepared("ANALYZE request_logs").await?;
        } else {
            for (i, expr) in COUNTS.iter().enumerate() {
                db.execute_unprepared(&format!(
                    "CREATE INDEX idx_logs_count_{i} ON request_logs(({expr}))"
                ))
                .await?;
            }
            // Keep the text in request_logs. FTS stores only trigrams and row IDs.
            db.execute_unprepared("CREATE VIRTUAL TABLE log_text USING fts5(model,upstream_model,request_id,request_ip,content='request_logs',tokenize='trigram')").await?;
            let add = "INSERT INTO log_text(rowid,model,upstream_model,request_id,request_ip) VALUES(NEW.rowid,NEW.model,NEW.upstream_model,NEW.request_id,NEW.request_ip);";
            let remove = "INSERT INTO log_text(log_text,rowid,model,upstream_model,request_id,request_ip) VALUES('delete',OLD.rowid,OLD.model,OLD.upstream_model,OLD.request_id,OLD.request_ip);";
            for (event, sql) in [("insert", add), ("delete", remove), ("update", "")] {
                let operation = if event == "update" {
                    "UPDATE OF model,upstream_model,request_id,request_ip"
                } else {
                    event
                };
                let body = if event == "update" {
                    format!("{remove} {add}")
                } else {
                    sql.to_owned()
                };
                db.execute_unprepared(&format!("CREATE TRIGGER log_text_{event} AFTER {operation} ON request_logs BEGIN {body} END")).await?;
            }
            db.execute_unprepared("INSERT INTO log_text(log_text) VALUES('rebuild')")
                .await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        if manager.get_database_backend() == DbBackend::Postgres {
            for name in ["idx_logs_counts", "idx_logs_text", "idx_logs_model_text"] {
                db.execute_unprepared(&format!("DROP INDEX IF EXISTS {name}"))
                    .await?;
            }
        } else {
            for event in ["insert", "delete", "update"] {
                db.execute_unprepared(&format!("DROP TRIGGER log_text_{event}"))
                    .await?;
            }
            db.execute_unprepared("DROP TABLE log_text").await?;
            for i in 0..COUNTS.len() {
                db.execute_unprepared(&format!("DROP INDEX idx_logs_count_{i}"))
                    .await?;
            }
        }
        Ok(())
    }
}
