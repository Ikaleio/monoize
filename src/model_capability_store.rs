use crate::db::{DbPool, WriteTransaction};
use crate::db_cache::{SnapshotCache, request_path_ttl};
use crate::entity::{model_capability_aliases as aliases, model_capability_rules as rules};
use crate::urp::capabilities::{
    CapabilityCatalog, ModelAliasRule, ModelCapabilityRule, builtin_capability_rules,
};
use jiff::Timestamp;
use sea_orm::{EntityTrait, Set, sea_query::OnConflict};
use serde::Serialize;
use std::sync::{Arc, RwLock};

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityRuleOrigin {
    Builtin,
    BuiltinOverride,
    Custom,
}

#[derive(Debug, Serialize)]
pub struct CapabilityRuleView {
    #[serde(flatten)]
    pub rule: ModelCapabilityRule,
    pub origin: CapabilityRuleOrigin,
    pub builtin_default: Option<ModelCapabilityRule>,
    pub updated_at: Option<String>,
}

impl CapabilityRuleView {
    fn persisted(
        rule: ModelCapabilityRule,
        builtin_default: Option<ModelCapabilityRule>,
        updated_at: String,
    ) -> Self {
        Self {
            rule,
            origin: if builtin_default.is_some() {
                CapabilityRuleOrigin::BuiltinOverride
            } else {
                CapabilityRuleOrigin::Custom
            },
            builtin_default,
            updated_at: Some(updated_at),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct ModelAliasView {
    #[serde(flatten)]
    pub rule: ModelAliasRule,
    pub updated_at: String,
}

impl From<aliases::Model> for ModelAliasView {
    fn from(row: aliases::Model) -> Self {
        Self {
            rule: ModelAliasRule {
                id: row.id,
                enabled: row.enabled != 0,
                priority: row.priority,
                pattern: row.pattern,
                target_model: row.target_model,
                description: row.description,
            },
            updated_at: row.updated_at,
        }
    }
}

#[derive(Debug)]
pub enum ModelCapabilityStoreError {
    Invalid(String),
    InvalidPatch(&'static str, &'static str),
    NotFound(&'static str),
    Internal(String),
}

#[derive(Clone)]
pub struct ModelCapabilityStore {
    backend: Backend,
}

#[derive(Clone)]
enum Backend {
    Db {
        db: DbPool,
        catalog: SnapshotCache<CapabilityCatalog>,
    },
    Memory(Arc<RwLock<Arc<CapabilityCatalog>>>),
}

impl ModelCapabilityStore {
    pub fn new(db: DbPool, is_replica: bool) -> Self {
        Self {
            backend: Backend::Db {
                db,
                catalog: SnapshotCache::new(request_path_ttl(is_replica)),
            },
        }
    }

    pub fn in_memory(rules: Vec<ModelCapabilityRule>, aliases: Vec<ModelAliasRule>) -> Self {
        let catalog = Arc::new(CapabilityCatalog::with_overrides(rules, aliases));
        Self {
            backend: Backend::Memory(Arc::new(RwLock::new(catalog))),
        }
    }

    pub fn replace_in_memory(&self, rules: Vec<ModelCapabilityRule>, aliases: Vec<ModelAliasRule>) {
        if let Backend::Memory(catalog) = &self.backend {
            let next = Arc::new(CapabilityCatalog::with_overrides(rules, aliases));
            *catalog.write().unwrap_or_else(|e| e.into_inner()) = next;
        }
    }

    fn db(&self) -> Result<&DbPool, String> {
        match &self.backend {
            Backend::Db { db, .. } => Ok(db),
            Backend::Memory(_) => Err("capability store is read-only in memory mode".into()),
        }
    }

    pub(crate) fn invalidate(&self) {
        if let Backend::Db { catalog, .. } = &self.backend {
            catalog.invalidate();
        }
    }

    async fn begin_change(&self) -> Result<WriteTransaction, ModelCapabilityStoreError> {
        self.db()
            .map_err(ModelCapabilityStoreError::Internal)?
            .begin_write()
            .await
            .map_err(|e| ModelCapabilityStoreError::Internal(e.to_string()))
    }

    async fn commit_change(
        &self,
        write: WriteTransaction,
    ) -> Result<(), ModelCapabilityStoreError> {
        use ModelCapabilityStoreError::Internal;
        crate::settings::bump_config_epoch_in_tx(self.db().map_err(Internal)?, &write)
            .await
            .map_err(Internal)?;
        write.commit().await.map_err(|e| Internal(e.to_string()))?;
        self.invalidate();
        Ok(())
    }

    pub async fn catalog(&self) -> Result<Arc<CapabilityCatalog>, String> {
        let catalog = match &self.backend {
            Backend::Db { catalog, .. } => catalog,
            Backend::Memory(catalog) => {
                return Ok(catalog.read().unwrap_or_else(|e| e.into_inner()).clone());
            }
        };
        catalog
            .get_or_load(|| {
                let store = self.clone();
                async move {
                    let (rules, aliases) = tokio::try_join!(store.rule_rows(), store.alias_rows())?;
                    let rules = rules
                        .into_iter()
                        .map(|row| decode_rule(row).map(|(rule, _)| rule))
                        .collect::<Result<_, _>>()?;
                    let aliases = aliases
                        .into_iter()
                        .map(|row| ModelAliasView::from(row).rule)
                        .collect();
                    Ok(CapabilityCatalog::with_overrides(rules, aliases))
                }
            })
            .await
    }

    pub async fn list_merged_rules(&self) -> Result<Vec<CapabilityRuleView>, String> {
        let rows = self.rule_rows().await?;
        let mut builtins = builtin_capability_rules();
        let mut views = Vec::with_capacity(rows.len() + builtins.len());
        for row in rows {
            let (rule, updated_at) = decode_rule(row)?;
            let builtin = builtins
                .iter()
                .position(|builtin| builtin.id == rule.id)
                .map(|position| builtins.swap_remove(position));
            views.push(CapabilityRuleView::persisted(rule, builtin, updated_at));
        }
        views.extend(builtins.into_iter().map(|rule| CapabilityRuleView {
            rule,
            origin: CapabilityRuleOrigin::Builtin,
            builtin_default: None,
            updated_at: None,
        }));
        views.sort_unstable_by(|a, b| {
            (a.rule.priority, &a.rule.id).cmp(&(b.rule.priority, &b.rule.id))
        });
        Ok(views)
    }

    pub async fn upsert_rule(
        &self,
        rule: ModelCapabilityRule,
    ) -> Result<CapabilityRuleView, ModelCapabilityStoreError> {
        use ModelCapabilityStoreError::{Internal, Invalid};
        rule.validate().map_err(|(field, message)| match field {
            Some(field) => ModelCapabilityStoreError::InvalidPatch(field, message),
            None => Invalid(message.into()),
        })?;
        let builtin = if rule.id.starts_with("builtin:") {
            Some(
                builtin_capability_rules()
                    .into_iter()
                    .find(|builtin| builtin.id == rule.id)
                    .ok_or_else(|| {
                        Invalid(format!("unknown built-in capability rule: {}", rule.id))
                    })?,
            )
        } else {
            None
        };
        let updated_at = crate::timestamps::rfc3339(Timestamp::now());
        let insert = rules::Entity::insert(rules::ActiveModel {
            id: Set(rule.id.clone()),
            enabled: Set(i32::from(rule.enabled)),
            priority: Set(rule.priority),
            match_json: Set(
                serde_json::to_string(&rule.matcher).map_err(|e| Internal(e.to_string()))?
            ),
            patch_json: Set(
                serde_json::to_string(&rule.patch).map_err(|e| Internal(e.to_string()))?
            ),
            description: Set(rule.description.clone()),
            updated_at: Set(updated_at.clone()),
        })
        .on_conflict(
            OnConflict::column(rules::Column::Id)
                .update_columns([
                    rules::Column::Enabled,
                    rules::Column::Priority,
                    rules::Column::MatchJson,
                    rules::Column::PatchJson,
                    rules::Column::Description,
                    rules::Column::UpdatedAt,
                ])
                .to_owned(),
        );
        let write = self.begin_change().await?;
        insert
            .exec_without_returning(&*write)
            .await
            .map_err(|e| Internal(e.to_string()))?;
        self.commit_change(write).await?;
        Ok(CapabilityRuleView::persisted(rule, builtin, updated_at))
    }

    pub async fn delete_rule(&self, id: String) -> Result<(), ModelCapabilityStoreError> {
        let write = self.begin_change().await?;
        let result = rules::Entity::delete_by_id(id)
            .exec(&*write)
            .await
            .map_err(|e| ModelCapabilityStoreError::Internal(e.to_string()))?;
        if result.rows_affected == 0 {
            return Err(ModelCapabilityStoreError::NotFound(
                "capability rule not found",
            ));
        }
        self.commit_change(write).await
    }

    pub async fn list_aliases(&self) -> Result<Vec<ModelAliasView>, String> {
        let mut rows = self.alias_rows().await?;
        rows.sort_unstable_by(|a, b| (a.priority, &a.id).cmp(&(b.priority, &b.id)));
        Ok(rows.into_iter().map(ModelAliasView::from).collect())
    }

    pub async fn upsert_alias(
        &self,
        rule: ModelAliasRule,
    ) -> Result<ModelAliasView, ModelCapabilityStoreError> {
        use ModelCapabilityStoreError::{Internal, Invalid};
        rule.validate().map_err(Invalid)?;
        let updated_at = crate::timestamps::rfc3339(Timestamp::now());
        let insert = aliases::Entity::insert(aliases::ActiveModel {
            id: Set(rule.id.clone()),
            enabled: Set(i32::from(rule.enabled)),
            priority: Set(rule.priority),
            pattern: Set(rule.pattern.clone()),
            target_model: Set(rule.target_model.clone()),
            description: Set(rule.description.clone()),
            updated_at: Set(updated_at.clone()),
        })
        .on_conflict(
            OnConflict::column(aliases::Column::Id)
                .update_columns([
                    aliases::Column::Enabled,
                    aliases::Column::Priority,
                    aliases::Column::Pattern,
                    aliases::Column::TargetModel,
                    aliases::Column::Description,
                    aliases::Column::UpdatedAt,
                ])
                .to_owned(),
        );
        let write = self.begin_change().await?;
        insert
            .exec_without_returning(&*write)
            .await
            .map_err(|e| Internal(e.to_string()))?;
        self.commit_change(write).await?;
        Ok(ModelAliasView { rule, updated_at })
    }

    pub async fn delete_alias(&self, id: String) -> Result<(), ModelCapabilityStoreError> {
        let write = self.begin_change().await?;
        let result = aliases::Entity::delete_by_id(id)
            .exec(&*write)
            .await
            .map_err(|e| ModelCapabilityStoreError::Internal(e.to_string()))?;
        if result.rows_affected == 0 {
            return Err(ModelCapabilityStoreError::NotFound("model alias not found"));
        }
        self.commit_change(write).await
    }

    async fn rule_rows(&self) -> Result<Vec<rules::Model>, String> {
        rules::Entity::find()
            .all(self.db()?.read())
            .await
            .map_err(|e| e.to_string())
    }

    async fn alias_rows(&self) -> Result<Vec<aliases::Model>, String> {
        aliases::Entity::find()
            .all(self.db()?.read())
            .await
            .map_err(|e| e.to_string())
    }
}

fn decode_rule(row: rules::Model) -> Result<(ModelCapabilityRule, String), String> {
    let matcher = serde_json::from_str(&row.match_json)
        .map_err(|e| format!("invalid matcher for capability rule '{}': {e}", row.id))?;
    let patch = serde_json::from_str(&row.patch_json)
        .map_err(|e| format!("invalid patch for capability rule '{}': {e}", row.id))?;
    Ok((
        ModelCapabilityRule {
            id: row.id,
            enabled: row.enabled != 0,
            priority: row.priority,
            matcher,
            patch,
            description: row.description,
        },
        row.updated_at,
    ))
}
