use super::columns::{add_column_if_missing, drop_column_if_exists};
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

const TABLE: &str = "monoize_providers";

// `forwarding` replaces `extra_fields_whitelist` and `strip_cross_protocol_nested_extra`, and the
// settings of the same names. They stay in the database although nothing reads them: a deployment
// that fails puts the previous binary back without undoing this migration, and that one needs them.
#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        add_column_if_missing(
            manager.get_connection(),
            manager.get_database_backend(),
            TABLE,
            "forwarding",
            "TEXT NOT NULL DEFAULT '{}'",
        )
        .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let backend = manager.get_database_backend();
        drop_column_if_exists(manager.get_connection(), backend, TABLE, "forwarding").await
    }
}
