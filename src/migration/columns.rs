use sea_orm::{ConnectionTrait, DbBackend, Statement};
use sea_orm_migration::prelude::*;

pub(super) async fn add_column_if_missing(
    conn: &SchemaManagerConnection<'_>,
    backend: DbBackend,
    table: &str,
    column: &str,
    definition: &str,
) -> Result<(), DbErr> {
    if column_exists(conn, backend, table, column).await? {
        return Ok(());
    }
    let sql = match backend {
        DbBackend::Sqlite => format!("ALTER TABLE {table} ADD COLUMN {column} {definition}"),
        DbBackend::Postgres => {
            format!("ALTER TABLE {table} ADD COLUMN IF NOT EXISTS {column} {definition}")
        }
        _ => return Ok(()),
    };
    conn.execute_raw(Statement::from_string(backend, sql))
        .await?;
    Ok(())
}

pub(super) async fn drop_column_if_exists(
    conn: &SchemaManagerConnection<'_>,
    backend: DbBackend,
    table: &str,
    column: &str,
) -> Result<(), DbErr> {
    if !column_exists(conn, backend, table, column).await? {
        return Ok(());
    }
    let sql = match backend {
        DbBackend::Sqlite => format!("ALTER TABLE {table} DROP COLUMN {column}"),
        DbBackend::Postgres => format!("ALTER TABLE {table} DROP COLUMN IF EXISTS {column}"),
        _ => return Ok(()),
    };
    conn.execute_raw(Statement::from_string(backend, sql))
        .await?;
    Ok(())
}

pub(super) async fn column_exists(
    conn: &SchemaManagerConnection<'_>,
    backend: DbBackend,
    table: &str,
    column: &str,
) -> Result<bool, DbErr> {
    let sql = match backend {
        DbBackend::Sqlite => format!("PRAGMA table_info({table})"),
        DbBackend::Postgres => format!(
            "SELECT column_name AS name FROM information_schema.columns WHERE table_name = '{table}'"
        ),
        _ => return Ok(false),
    };
    let rows = conn
        .query_all_raw(Statement::from_string(backend, sql))
        .await?;
    Ok(rows
        .into_iter()
        .filter_map(|row| row.try_get::<String>("", "name").ok())
        .any(|name| name == column))
}
