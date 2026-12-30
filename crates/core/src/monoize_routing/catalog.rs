use super::discovery::ModelIndex;
use super::types::{MonoizeChannel, MonoizeModelEntry, MonoizeProvider};
use crate::glob::case_sensitive_glob_match;
use dashmap::DashMap;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const MAX_WILDCARD_CACHE_ENTRIES: usize = 512;

/// DPT-RC2: enabled providers in routing order, each reduced to its enabled
/// channels with positive weight.
pub struct RoutingCatalog {
    providers: Vec<CatalogProvider>,
    has_wildcards: bool,
    pub(crate) models: Arc<ModelIndex>,
    providers_by_model: DashMap<String, Arc<[MonoizeProvider]>>,
    wildcard_cached: AtomicUsize,
}

/// Templates hold empty `channels`/`models` so per-model projections clone
/// only the rows they return.
struct CatalogProvider {
    template: MonoizeProvider,
    channels: Vec<CatalogChannel>,
}

struct CatalogChannel {
    template: MonoizeChannel,
    models: HashMap<String, MonoizeModelEntry>,
    wildcard_models: Vec<(String, MonoizeModelEntry)>,
}

impl CatalogChannel {
    fn wildcard_entry(&self, model: &str) -> Option<&MonoizeModelEntry> {
        self.wildcard_models
            .iter()
            .find(|(pattern, _)| case_sensitive_glob_match(pattern, model))
            .map(|(_, entry)| entry)
    }

    fn project(&self, model: &str) -> Option<MonoizeChannel> {
        let entry = self
            .models
            .get(model)
            .or_else(|| self.wildcard_entry(model))?;
        let mut projected = self.template.clone();
        projected.models = HashMap::from([(model.to_string(), entry.clone())]);
        projected.wildcard_models.clear();
        Some(projected)
    }
}

impl RoutingCatalog {
    /// Exact model names a local client can use, subject to the same filtering as /v1/models.
    pub fn visible_names(
        &self,
        auth: crate::auth::AuthResult,
        redirects: &[super::redirects::CompiledModelRedirectRule],
    ) -> Vec<String> {
        self.models
            .visible(auth, redirects, &HashMap::new())
            .iter()
            .map(|model| model.id.to_string())
            .collect()
    }

    pub fn build(providers: Vec<MonoizeProvider>) -> Self {
        Self::build_with_advertised(providers, &[])
    }

    pub(crate) fn build_with_advertised(
        providers: Vec<MonoizeProvider>,
        advertise_models: &[String],
    ) -> Self {
        let mut has_wildcards = false;
        let providers = providers
            .into_iter()
            .filter(|provider| provider.enabled)
            .map(|mut template| {
                let channels = std::mem::take(&mut template.channels)
                    .into_iter()
                    .filter(|channel| channel.enabled && channel.weight > 0)
                    .map(|mut template| {
                        has_wildcards |= !template.wildcard_models.is_empty();
                        CatalogChannel {
                            models: std::mem::take(&mut template.models),
                            wildcard_models: std::mem::take(&mut template.wildcard_models),
                            template,
                        }
                    })
                    .collect();
                CatalogProvider { template, channels }
            })
            .collect::<Vec<_>>();
        let mut exact_models: HashSet<&str> = HashSet::new();
        let mut all_groups: Vec<String> = Vec::new();
        for provider in &providers {
            for group in &provider.template.group_ids {
                if !all_groups.contains(group) {
                    all_groups.push(group.clone());
                }
            }
            for channel in &provider.channels {
                exact_models.extend(channel.models.keys().map(String::as_str));
            }
        }
        if all_groups.is_empty() {
            all_groups.push("default".to_owned());
        }
        let advertised_entry = MonoizeModelEntry { redirect: None };
        let mut advertised_rows: Vec<(Vec<String>, HashMap<String, MonoizeModelEntry>)> =
            Vec::new();
        for id in advertise_models {
            if id.trim().is_empty() || id.contains(['*', '?']) || exact_models.contains(id.as_str())
            {
                continue;
            }
            let mut matched_groups = Vec::new();
            for provider in &providers {
                if provider
                    .channels
                    .iter()
                    .any(|ch| ch.wildcard_entry(id).is_some())
                {
                    for group in &provider.template.group_ids {
                        if !matched_groups.contains(group) {
                            matched_groups.push(group.clone());
                        }
                    }
                }
            }
            if matched_groups.is_empty() {
                matched_groups.clone_from(&all_groups);
            }
            advertised_rows.push((
                matched_groups,
                HashMap::from([(id.clone(), advertised_entry.clone())]),
            ));
        }
        let models = ModelIndex::build(
            providers
                .iter()
                .map(|p| {
                    (
                        p.template.group_ids.as_slice(),
                        p.channels
                            .iter()
                            .flat_map(|ch| ch.models.iter())
                            .collect::<Vec<_>>(),
                    )
                })
                .chain(
                    advertised_rows
                        .iter()
                        .map(|(groups, map)| (groups.as_slice(), map.iter().collect::<Vec<_>>())),
                )
                .map(|(groups, entries)| (groups, entries.into_iter())),
        );
        Self {
            providers,
            has_wildcards,
            models: Arc::new(models),
            providers_by_model: DashMap::new(),
            wildcard_cached: AtomicUsize::new(0),
        }
    }

    /// Names available for model discovery, in catalog order.
    pub fn model_names(&self) -> Vec<String> {
        self.models.names()
    }

    pub(crate) fn contains_exact_model(&self, model: &str) -> bool {
        self.models.contains(model)
    }

    pub(crate) fn has_eligible_provider(&self, groups: &Option<Vec<String>>) -> bool {
        self.providers.iter().any(|provider| {
            super::groups::is_provider_group_eligible(&provider.template.group_ids, groups)
        })
    }

    fn matches_wildcard_model(&self, model: &str) -> bool {
        self.has_wildcards
            && self
                .providers
                .iter()
                .flat_map(|p| &p.channels)
                .any(|channel| channel.wildcard_entry(model).is_some())
    }

    pub(crate) fn contains_model(&self, model: &str) -> bool {
        self.contains_exact_model(model) || self.matches_wildcard_model(model)
    }

    pub fn providers_for_model(&self, model: &str) -> Arc<[MonoizeProvider]> {
        if let Some(cached) = self.providers_by_model.get(model) {
            return Arc::clone(&cached);
        }
        let exact = self.contains_exact_model(model);
        if !exact && !self.has_wildcards {
            return Arc::from([]);
        }
        let project = || {
            self.providers
                .iter()
                .filter_map(|provider| {
                    let channels = provider
                        .channels
                        .iter()
                        .filter_map(|channel| channel.project(model))
                        .collect::<Vec<_>>();
                    (!channels.is_empty()).then(|| MonoizeProvider {
                        channels,
                        ..provider.template.clone()
                    })
                })
                .collect::<Arc<[_]>>()
        };
        if exact {
            let slot = self.providers_by_model.entry(model.to_owned());
            return Arc::clone(&slot.or_insert_with(project));
        }
        let providers = project();
        if !providers.is_empty()
            && self.wildcard_cached.load(Ordering::Relaxed) < MAX_WILDCARD_CACHE_ENTRIES
            && let dashmap::mapref::entry::Entry::Vacant(slot) =
                self.providers_by_model.entry(model.to_owned())
            && self
                .wildcard_cached
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                    (n < MAX_WILDCARD_CACHE_ENTRIES).then_some(n + 1)
                })
                .is_ok()
        {
            slot.insert(Arc::clone(&providers));
        }
        providers
    }
}
