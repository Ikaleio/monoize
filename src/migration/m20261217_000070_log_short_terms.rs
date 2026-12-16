use sea_orm::{ConnectionTrait, DbBackend};
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

// OFFSET 0 folds the fields once per row. The default SQL function cost
// prices a full set of pairs like a scalar operation. At 1.35M rows this
// made LIMIT 101 scan the entire time index even for absent substrings.
const INDEX: &str = r#"
CREATE OR REPLACE FUNCTION monoize_log_short_terms(text, text, text, text) RETURNS text[]
LANGUAGE sql IMMUTABLE PARALLEL SAFE COST 1500 AS $$
    SELECT string_to_array(s, NULL) || ARRAY(
        SELECT substr(s, i, 2) FROM generate_series(1, length(s) - 1) i
    )
    FROM (SELECT lower((coalesce($1,'') || chr(1) || coalesce($2,'') || chr(1) ||
                       coalesce($3,'') || chr(1) || coalesce($4,'')) COLLATE "C") AS s OFFSET 0) input
$$;
CREATE INDEX IF NOT EXISTS idx_logs_short_terms ON request_logs USING gin
    (monoize_log_short_terms(model,upstream_model,request_id,request_ip));
ANALYZE request_logs;
"#;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        if manager.get_database_backend() == DbBackend::Postgres {
            manager.get_connection().execute_unprepared(INDEX).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        if manager.get_database_backend() == DbBackend::Postgres {
            manager
                .get_connection()
                .execute_unprepared(
                    "DROP INDEX idx_logs_short_terms;
                     DROP FUNCTION monoize_log_short_terms(text, text, text, text);",
                )
                .await?;
        }
        Ok(())
    }
}
