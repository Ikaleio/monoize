use crate::entity::system_settings::{Column, Entity};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, Statement};
use sea_orm_migration::prelude::*;
use serde_json::Value;

#[derive(DeriveMigrationName)]
pub struct Migration;

const FIELD: &str = "responses_ws_prefix_index_max_bytes";

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let profiles = Entity::find()
            .filter(Column::Key.starts_with("runtime/"))
            .all(db)
            .await?;
        // Old profiles persisted every default, without tracking which values
        // were explicitly chosen. Only interpret 64 MiB as automatic once.
        for profile in profiles {
            let Ok(Value::Object(mut values)) = serde_json::from_str(&profile.value) else {
                continue;
            };
            if values.get(FIELD).and_then(Value::as_u64) != Some(64 << 20) {
                continue;
            }
            values.remove(FIELD);
            let updated = crate::timestamps::rfc3339(jiff::Timestamp::now());
            db.execute_raw(Statement::from_sql_and_values(
                manager.get_database_backend(),
                "UPDATE system_settings SET value=$1, updated_at=$2 WHERE key=$3 AND value=$4",
                [
                    Value::Object(values).to_string().into(),
                    updated.into(),
                    profile.key.into(),
                    profile.value.into(),
                ],
            ))
            .await?;
        }
        Ok(())
    }

    // Omitting the field restores the old binary's 64 MiB default on rollback.
    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}
