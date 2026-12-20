use sea_orm::{ConnectionTrait, DbBackend};
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

const TABLES: [&str; 2] = ["monoize_providers", "api_keys"];
const COLUMNS: [(&str, &str); 3] = [
    ("media_policy_json", "TEXT NOT NULL DEFAULT '{}'"),
    ("downstream_wire_json", "TEXT NOT NULL DEFAULT '{}'"),
    ("capability_overrides_json", "TEXT NOT NULL DEFAULT '[]'"),
];

const PRIOR_KEY_ACCESS_COLUMNS: &str =
    "key, user_id, name, enabled, expires_at, sub_account_enabled,
    model_limits, ip_whitelist, group_routing_mode,
    group_ids, max_multiplier, transforms, model_redirects,
    reasoning_envelope_enabled, request_capture_mode, request_capture_retention, responses_ws_mode";

const NEW_KEY_ACCESS_COLUMNS: &str = "key, user_id, name, enabled, expires_at, sub_account_enabled,
    model_limits, ip_whitelist, group_routing_mode,
    group_ids, max_multiplier, transforms, media_policy_json, downstream_wire_json, capability_overrides_json,
    model_redirects, reasoning_envelope_enabled, request_capture_mode, request_capture_retention, responses_ws_mode";

async fn replace_key_access_trigger(
    conn: &SchemaManagerConnection<'_>,
    columns: &str,
) -> Result<(), DbErr> {
    conn.execute_unprepared(&format!(
        "DROP TRIGGER IF EXISTS monoize_key_access ON api_keys;
         CREATE TRIGGER monoize_key_access AFTER DELETE OR UPDATE OF
             {columns}
             ON api_keys FOR EACH STATEMENT EXECUTE FUNCTION monoize_access_changed();"
    ))
    .await?;
    Ok(())
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        let backend = manager.get_database_backend();
        for table in TABLES {
            for (column, definition) in COLUMNS {
                super::columns::add_column_if_missing(conn, backend, table, column, definition)
                    .await?;
            }
        }
        if backend == DbBackend::Postgres {
            replace_key_access_trigger(conn, NEW_KEY_ACCESS_COLUMNS).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        let backend = manager.get_database_backend();
        if backend == DbBackend::Postgres {
            replace_key_access_trigger(conn, PRIOR_KEY_ACCESS_COLUMNS).await?;
        }
        for table in TABLES {
            for (column, _) in COLUMNS {
                super::columns::drop_column_if_exists(conn, backend, table, column).await?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::DbPool;
    use crate::migration::Migrator;
    use crate::monoize_routing::MonoizeRoutingStore;
    use crate::settings::SettingsStore;
    use crate::users::UserStore;
    use sea_orm::ConnectionTrait;
    use serde_json::json;

    async fn legacy_database() -> DbPool {
        let pool = DbPool::connect("sqlite::memory:").await.unwrap();
        let db = pool.read();
        let prior_steps = (Migrator::migrations().len() - 1) as u32;
        Migrator::up(db, Some(prior_steps)).await.unwrap();
        let rules = json!([
            {"transform":"compress_user_message_images","phase":"request","config":{"output_format":"jpg"}},
            {"transform":"split_sse_frames","phase":"response","config":{"max_frame_length":2048}},
            {"transform":"system_to_developer_role","phase":"request","models":["o*"]},
            {"transform":"remove_anthropic_billing_header","phase":"request","config":{}}
        ]).to_string();
        let stamp = "2026-12-20T00:00:00Z";
        db.execute_raw(pool.stmt(
            "INSERT INTO users (id, username, password_hash, role, created_at, updated_at)
             VALUES ('u', 'owner', '', 'user', $1, $1)",
            vec![stamp.into()],
        ))
        .await
        .unwrap();
        // Cross a full batch, including the cursor boundary.
        for sql in [
            "WITH RECURSIVE ids(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM ids WHERE i < 200)
             INSERT INTO monoize_providers (id, name, transforms, created_at, updated_at)
             SELECT printf('p%03d', i), printf('Provider%d', i), $1, $2, $2 FROM ids",
            "INSERT INTO api_keys (id, user_id, name, key_prefix, key, model_limits, transforms, created_at)
             VALUES ('k','u','Key','prefix','legacy-key','[]',$1,$2)",
            "INSERT INTO system_settings (key, value, updated_at) VALUES ('global_transforms',$1,$2)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        ] {
            db.execute_raw(pool.stmt(sql, vec![rules.as_str().into(), stamp.into()])).await.unwrap();
        }
        Migrator::up(db, None).await.unwrap();
        pool
    }

    #[tokio::test]
    async fn replicas_and_migrated_rows_expose_the_same_policies() {
        let pool = legacy_database().await;
        let providers = MonoizeRoutingStore::new_read_only(pool.clone())
            .await
            .unwrap();
        let settings = SettingsStore::new_read_only(pool.clone()).await.unwrap();
        let (sender, _) = tokio::sync::broadcast::channel(1);
        let users =
            UserStore::new_for_role(pool.clone(), sender.clone(), Default::default(), None, true)
                .await
                .unwrap();
        let provider = providers.get_provider("p200").await.unwrap().unwrap();
        let global = settings.get_all().await.unwrap();
        let key = users.get_api_key_by_id("k").await.unwrap().unwrap();
        assert_eq!(
            provider.transforms[0].transform,
            "prompt_strip_anthropic_billing_header"
        );
        assert_eq!(
            key.transforms[0].transform,
            provider.transforms[0].transform
        );
        assert_eq!(
            global.global_transforms[0].transform,
            provider.transforms[0].transform
        );
        assert!(provider.media_policy.compress_input.is_some());
        assert!(provider.downstream_wire.is_empty());
        assert_eq!(
            provider.capability_overrides[0].models.as_deref().unwrap(),
            ["o*"]
        );
        assert!(key.media_policy.is_empty());
        assert_eq!(key.downstream_wire, global.global_downstream_wire);
        assert!(key.capability_overrides.is_empty());
        assert_eq!(global.global_media_policy, provider.media_policy);
        assert_eq!(
            global.global_downstream_wire.sse_max_frame_length,
            Some(2048)
        );
        assert_eq!(
            global.global_capability_overrides,
            provider.capability_overrides
        );

        MonoizeRoutingStore::new(pool.clone()).await.unwrap();
        let users = UserStore::new(pool.clone(), sender).await.unwrap();
        let settings = SettingsStore::new(pool.clone()).await.unwrap();
        for (table, expected) in [("monoize_providers", 200), ("api_keys", 1)] {
            let row = pool.read().query_one_raw(pool.stmt(
                &format!("SELECT COUNT(*) AS n FROM {table} WHERE transforms = $1 AND media_policy_json = $2
                          AND downstream_wire_json = $3 AND capability_overrides_json = $4"),
                vec![
                    serde_json::to_string(&global.global_transforms).unwrap().into(),
                    serde_json::to_string(&global.global_media_policy).unwrap().into(),
                    serde_json::to_string(&global.global_downstream_wire).unwrap().into(),
                    serde_json::to_string(&global.global_capability_overrides).unwrap().into(),
                ],
            )).await.unwrap().unwrap();
            assert_eq!(row.try_get::<i64>("", "n").unwrap(), expected);
        }
        let stored = settings.get("global_transforms").await.unwrap().unwrap();
        assert_eq!(stored, serde_json::to_string(&provider.transforms).unwrap());
        let updated = settings.get_all().await.unwrap();
        assert_eq!(updated.global_media_policy, global.global_media_policy);
        assert_eq!(
            updated.global_downstream_wire,
            global.global_downstream_wire
        );
        assert_eq!(
            updated.global_capability_overrides,
            global.global_capability_overrides
        );
        let reloaded = users.get_api_key_by_id("k").await.unwrap().unwrap();
        assert_eq!(reloaded.media_policy, key.media_policy);
        assert_eq!(reloaded.capability_overrides, key.capability_overrides);
    }
}
