use super::store::MonoizeRoutingStore;
use crate::legacy_transform_migration::migrate_transform_rows;

impl MonoizeRoutingStore {
    pub(super) async fn migrate_transform_rule_ids(&self) -> Result<(), String> {
        migrate_transform_rows(
            self.db()?,
            "monoize_providers",
            "migration.retired_transforms_to_typed.v1",
            "migration.provider_transform_rule_ids.v3",
        )
        .await
    }
}
