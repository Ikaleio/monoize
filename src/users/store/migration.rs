use super::UserStore;
use crate::legacy_transform_migration::migrate_transform_rows;

impl UserStore {
    pub(super) async fn migrate_transform_rule_ids(&self) -> Result<(), String> {
        migrate_transform_rows(
            &self.db,
            "api_keys",
            "migration.api_key_retired_transforms_to_typed.v1",
            "migration.api_key_transform_rule_ids.v3",
        )
        .await
    }
}
