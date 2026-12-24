use sea_orm::{ConnectionTrait, TransactionTrait};
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        execute_batch(
            manager,
            &[
                "CREATE TABLE model_capability_rules (
                    id TEXT NOT NULL PRIMARY KEY,
                    enabled INTEGER NOT NULL,
                    priority INTEGER NOT NULL,
                    match_json TEXT NOT NULL,
                    patch_json TEXT NOT NULL,
                    description TEXT,
                    updated_at TEXT NOT NULL
                )",
                "CREATE TABLE model_capability_aliases (
                    id TEXT NOT NULL PRIMARY KEY,
                    enabled INTEGER NOT NULL,
                    priority INTEGER NOT NULL,
                    pattern TEXT NOT NULL,
                    target_model TEXT NOT NULL,
                    description TEXT,
                    updated_at TEXT NOT NULL
                )",
            ],
        )
        .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        execute_batch(
            manager,
            &[
                "DROP TABLE model_capability_aliases",
                "DROP TABLE model_capability_rules",
            ],
        )
        .await
    }
}

async fn execute_batch(manager: &SchemaManager<'_>, statements: &[&str]) -> Result<(), DbErr> {
    let transaction = manager.get_connection().begin().await?;
    for statement in statements {
        transaction.execute_unprepared(statement).await?;
    }
    transaction.commit().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::DbPool;
    use crate::entity::model_metadata_records;
    use crate::migration::Migrator;
    use sea_orm::EntityTrait;

    #[tokio::test]
    async fn capability_migration_round_trip_preserves_metadata_and_prices() {
        let pool = DbPool::connect("sqlite::memory:").await.unwrap();
        let db = pool.read();
        Migrator::up(db, Some(62)).await.unwrap();
        db.execute_unprepared(
            "INSERT INTO model_metadata_records (model_id, max_input_tokens, raw_json, source, updated_at)
             VALUES ('capability-test', 4096, '{}', 'models.dev', '2026-12-06T00:00:00Z')",
        )
        .await
        .unwrap();
        db.execute_unprepared(
            "INSERT INTO model_prices (model_id, billing_mode, input_usd_per_1m, source, updated_at)
             VALUES ('capability-test', 'per_token', '0.125', 'manual', '2026-12-06T00:00:00Z')",
        )
        .await
        .unwrap();
        let metadata = || model_metadata_records::Entity::find_by_id("capability-test").one(db);
        let prices = async || {
            let sql =
                "SELECT input_usd_per_1m FROM model_prices WHERE model_id = 'capability-test'";
            let row = db.query_one_raw(pool.stmt(sql, vec![])).await.unwrap();
            row.unwrap().try_get::<String>("", "input_usd_per_1m")
        };
        let expected_metadata = metadata().await.unwrap().unwrap();
        let expected_price = prices().await.unwrap();

        let manager = SchemaManager::new(db);
        for up in [true, false, true] {
            if up {
                Migrator::up(db, Some(1)).await.unwrap();
            } else {
                Migrator::down(db, Some(1)).await.unwrap();
            }
            for table in ["model_capability_rules", "model_capability_aliases"] {
                assert_eq!(manager.has_table(table).await.unwrap(), up, "{table}");
            }
            assert_eq!(metadata().await.unwrap().unwrap(), expected_metadata);
            assert_eq!(prices().await.unwrap(), expected_price);
        }
    }
}
