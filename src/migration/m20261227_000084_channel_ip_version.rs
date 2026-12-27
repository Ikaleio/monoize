use super::columns::{add_column_if_missing, drop_column_if_exists};
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

const TABLE: &str = "monoize_channels";

// `ipv4` or `ipv6`. NULL leaves the choice to the system.
#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let backend = manager.get_database_backend();
        let connection = manager.get_connection();
        add_column_if_missing(connection, backend, TABLE, "ip_version", "TEXT").await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let backend = manager.get_database_backend();
        drop_column_if_exists(manager.get_connection(), backend, TABLE, "ip_version").await
    }
}
