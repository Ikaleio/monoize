use super::{ModelPriceRecord, ModelPriceStore};
use crate::monoize_routing::MonoizeRuntimeConfig;
use crate::settings::normalize_pricing_model_key;
use std::{collections::HashMap, sync::Arc};

/// Pricing and routing have separate namespaces. Capture the rules once
/// so retries and probes cannot mix two revisions of a price mapping.
#[derive(Debug, Clone, Default)]
pub struct PricingKeys {
    suffixes: HashMap<String, String>,
    aliases: HashMap<String, String>,
}

impl From<&MonoizeRuntimeConfig> for PricingKeys {
    fn from(runtime: &MonoizeRuntimeConfig) -> Self {
        Self {
            suffixes: runtime.reasoning_suffix_map.clone(),
            aliases: runtime.pricing_model_aliases.clone(),
        }
    }
}

impl PricingKeys {
    /// An explicit logical alias wins even if the Channel redirects to a
    /// priced model. Never silently substitute a different price on a miss.
    pub fn candidates(&self, upstream: &str, logical: &str) -> Vec<String> {
        let normalize = |id| normalize_pricing_model_key(id, &self.suffixes);
        let logical_key = normalize(logical);
        if let Some(target) = self
            .aliases
            .get(logical.trim())
            .or_else(|| self.aliases.get(&logical_key))
        {
            return vec![target.clone()];
        }
        if upstream == logical {
            return vec![logical_key];
        }
        let upstream_key = normalize(upstream);
        if let Some(target) = self
            .aliases
            .get(upstream.trim())
            .or_else(|| self.aliases.get(&upstream_key))
        {
            return vec![target.clone()];
        }
        if upstream_key == logical_key {
            vec![logical_key]
        } else {
            vec![upstream_key, logical_key]
        }
    }

    pub(crate) async fn load<'a>(
        self,
        store: &ModelPriceStore,
        routes: impl Iterator<Item = (&'a str, &'a str)>,
    ) -> Result<PriceSnapshot, String> {
        let mut ids: Vec<_> = routes
            .flat_map(|(upstream, logical)| self.candidates(upstream, logical))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        let rows = store.list_applicable_by_model_ids(&ids).await?;
        Ok(PriceSnapshot { keys: self, rows })
    }
}

#[derive(Debug, Clone, Default)]
pub struct PriceSnapshot {
    keys: PricingKeys,
    rows: HashMap<String, Arc<ModelPriceRecord>>,
}

impl PriceSnapshot {
    pub(crate) fn price(&self, upstream: &str, logical: &str) -> Option<&ModelPriceRecord> {
        self.keys
            .candidates(upstream, logical)
            .iter()
            .find_map(|key| self.rows.get(key).map(Arc::as_ref))
    }

    pub(crate) fn has_price(&self, upstream: &str, logical: &str) -> bool {
        self.price(upstream, logical).is_some()
    }

    pub(crate) fn resolve(
        &self,
        upstream: &str,
        logical: &str,
    ) -> (String, Option<Arc<ModelPriceRecord>>) {
        let mut keys = self.keys.candidates(upstream, logical).into_iter();
        let first = keys.next().expect("pricing always has a logical key");
        if let Some(row) = self.rows.get(&first) {
            return (first, Some(Arc::clone(row)));
        }
        for key in keys {
            if let Some(row) = self.rows.get(&key) {
                return (key, Some(Arc::clone(row)));
            }
        }
        (first, None)
    }
}
