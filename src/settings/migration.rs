use super::*;
use crate::legacy_transform_migration::lower_legacy_transform_rules;

const MARKER: &str = "migration.settings_retired_transforms_to_typed.v1";
pub(super) const POLICY_KEYS: [&str; 4] = [
    "global_transforms",
    "global_media_policy",
    "global_downstream_wire",
    "global_capability_overrides",
];

impl SystemSettings {
    pub(super) fn decode_policy(&mut self, key: &str, raw: &str) -> Result<(), String> {
        let invalid = |error: serde_json::Error| format!("invalid {key} JSON: {error}");
        match key {
            "global_transforms" => {
                self.global_transforms = serde_json::from_str(raw).map_err(invalid)?
            }
            "global_media_policy" => {
                self.global_media_policy = serde_json::from_str(raw).map_err(invalid)?
            }
            "global_downstream_wire" => {
                self.global_downstream_wire = serde_json::from_str(raw).map_err(invalid)?
            }
            "global_capability_overrides" => {
                self.global_capability_overrides = serde_json::from_str(raw).map_err(invalid)?
            }
            _ => unreachable!("not a global policy key"),
        }
        Ok(())
    }

    pub(super) fn policy_values(&self) -> Result<[(&'static str, String); 4], String> {
        let [transforms, media, wire, caps] = POLICY_KEYS;
        Ok([
            (
                transforms,
                serde_json::to_string(&self.global_transforms).map_err(|e| e.to_string())?,
            ),
            (
                media,
                serde_json::to_string(&self.global_media_policy).map_err(|e| e.to_string())?,
            ),
            (
                wire,
                serde_json::to_string(&self.global_downstream_wire).map_err(|e| e.to_string())?,
            ),
            (
                caps,
                serde_json::to_string(&self.global_capability_overrides)
                    .map_err(|e| e.to_string())?,
            ),
        ])
    }

    pub(super) fn lower_transform_rules(&mut self) -> Result<bool, String> {
        lower_legacy_transform_rules(
            &mut self.global_transforms,
            &mut self.global_media_policy,
            &mut self.global_downstream_wire,
            &mut self.global_capability_overrides,
        )
    }
}

impl SettingsStore {
    pub(super) async fn migrate_transform_rule_ids(&self) -> Result<(), String> {
        if self.get(MARKER).await?.as_deref() == Some("complete") {
            return Ok(());
        }
        let tx = self.db.begin_write().await.map_err(|e| e.to_string())?;
        let rows = system_settings::Entity::find()
            .filter(system_settings::Column::Key.is_in(POLICY_KEYS))
            .all(&*tx)
            .await
            .map_err(|e| e.to_string())?;
        let mut settings = SystemSettings::default();
        for row in rows {
            settings.decode_policy(&row.key, &row.value)?;
        }
        let mut values = vec![(MARKER, "complete".to_owned())];
        if settings.lower_transform_rules()? {
            values.extend(settings.policy_values()?);
        }
        store::save_values(&tx, values, Timestamp::now()).await?;
        tx.commit().await.map_err(|e| e.to_string())
    }
}
