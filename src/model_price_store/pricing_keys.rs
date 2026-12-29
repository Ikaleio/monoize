use super::{ModelPriceRecord, ModelPriceStore};
use crate::settings::SystemSettings;
use crate::settings::normalize_pricing_model_key;
use std::{collections::HashMap, sync::Arc};

/// Pricing and routing have separate namespaces. Capture the rules once
/// so retries and probes cannot mix two revisions of a price mapping.
#[derive(Debug, Clone, Default)]
pub struct PricingKeys {
    suffixes: HashMap<String, String>,
    aliases: HashMap<String, String>,
}

impl From<&SystemSettings> for PricingKeys {
    fn from(runtime: &SystemSettings) -> Self {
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
        // What looks like a reasoning suffix can be a part of the name, as in
        // `qwen3.8-max`, so the name as it is goes first.
        let names = |id: &str| {
            let base = normalize_pricing_model_key(id, &self.suffixes);
            [id.trim().to_owned(), base]
        };
        let mut keys = Vec::with_capacity(4);
        let (logical, upstream) = (names(logical), names(upstream));
        for names in [&logical, &upstream] {
            if let Some(target) = names.iter().find_map(|name| self.aliases.get(name)) {
                return vec![target.clone()];
            }
        }
        for key in upstream.into_iter().chain(logical) {
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
        keys
    }

    pub(crate) async fn load<'a>(
        &self,
        store: &ModelPriceStore,
        routes: impl Iterator<Item = (&'a str, &'a str)>,
    ) -> Result<PriceSnapshot, String> {
        let mut ids: Vec<_> = routes
            .flat_map(|(upstream, logical)| self.candidates(upstream, logical))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        let rows = store.list_applicable_by_model_ids(&ids).await?;
        Ok(PriceSnapshot {
            keys: self.clone(),
            rows,
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct PriceSnapshot {
    keys: PricingKeys,
    rows: HashMap<String, Arc<ModelPriceRecord>>,
}

impl PriceSnapshot {
    pub(crate) fn row(&self, key: &str) -> Option<&ModelPriceRecord> {
        self.rows.get(key).map(Arc::as_ref)
    }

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
