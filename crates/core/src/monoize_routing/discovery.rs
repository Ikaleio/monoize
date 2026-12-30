use super::types::MonoizeModelEntry;
use crate::auth::AuthResult;
use crate::exact_decimal::Multiplier;
use crate::monoize_routing::redirects::{CompiledModelRedirectRule, RequestKind};
use dashmap::DashMap;
use dashmap::mapref::entry::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

/// Redirects are a single ordered rewrite, not a chain of aliases.
pub(crate) fn redirect_target<'a>(
    model: &str,
    rules: &'a [CompiledModelRedirectRule],
    kind: Option<RequestKind>,
) -> Option<&'a str> {
    rules
        .iter()
        .find(|rule| rule.matches(model, kind))
        .map(|rule| rule.replace())
}

/// Token limits advertised by the model catalog.
pub struct ModelTokenLimits {
    pub max_input_tokens: Option<i64>,
    pub max_output_tokens: Option<i64>,
    pub max_tokens: Option<i64>,
    /// End of the first context price band, when requested for a model picker.
    pub context_band: Option<i64>,
}

pub(crate) struct VisibleModel {
    pub id: Arc<str>,
    pub target: Arc<str>,
}

struct IndexedModel {
    id: Arc<str>,
    groups: HashSet<Arc<str>>,
}

impl IndexedModel {
    fn eligible(
        &self,
        groups: Option<&[String]>,
        ceiling: Option<Multiplier>,
        group_ratios: &HashMap<String, String>,
    ) -> bool {
        let fits_group = |group_id: &str| {
            let Some(max) = ceiling else {
                return true;
            };
            group_ratios
                .get(group_id)
                .and_then(|raw| Multiplier::parse(raw).ok())
                .unwrap_or(Multiplier::ONE)
                <= max
        };
        match groups {
            None => match ceiling {
                None => true,
                Some(max) if self.groups.is_empty() => Multiplier::ONE <= max,
                Some(_) => self.groups.iter().any(|g| fits_group(g.as_ref())),
            },
            Some(groups) => groups
                .iter()
                .any(|g| self.groups.contains(g.as_str()) && fits_group(g.as_str())),
        }
    }
}

// Cache by effective policy, not key ID: subscriptions and group ratios can change independently.
#[derive(PartialEq, Eq, Hash)]
struct Policy {
    groups: Option<Vec<String>>,
    ceiling: Option<Multiplier>,
    allowed: Vec<String>,
    redirects: Vec<(String, String)>,
    ratio_key: Vec<(String, String)>,
}

pub(crate) struct ModelIndex {
    models: Vec<IndexedModel>,
    views: DashMap<Policy, Arc<[VisibleModel]>>,
}

impl ModelIndex {
    pub(super) fn build<'a, I>(providers: impl Iterator<Item = (&'a [String], I)>) -> Self
    where
        I: Iterator<Item = (&'a String, &'a MonoizeModelEntry)>,
    {
        let mut models = BTreeMap::new();
        for (groups, entries) in providers {
            let groups: Vec<Arc<str>> = groups.iter().map(|g| Arc::from(g.as_str())).collect();
            for (id, _entry) in entries {
                let model = models.entry(id).or_insert_with(|| IndexedModel {
                    id: Arc::from(id.as_str()),
                    groups: HashSet::new(),
                });
                for group in &groups {
                    model.groups.insert(Arc::clone(group));
                }
            }
        }
        Self {
            models: models.into_values().collect(),
            views: DashMap::new(),
        }
    }

    fn get(&self, id: &str) -> Option<&IndexedModel> {
        self.models
            .binary_search_by(|m| m.id.as_ref().cmp(id))
            .ok()
            .map(|i| &self.models[i])
    }

    pub(super) fn contains(&self, id: &str) -> bool {
        self.get(id).is_some()
    }

    pub(crate) fn names(&self) -> Vec<String> {
        self.models.iter().map(|m| m.id.to_string()).collect()
    }

    pub(crate) fn visible(
        &self,
        auth: AuthResult,
        global: &[CompiledModelRedirectRule],
        group_ratios: &HashMap<String, String>,
    ) -> Arc<[VisibleModel]> {
        let mut ratio_key: Vec<(String, String)> = if auth.max_multiplier.is_some() {
            group_ratios
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        } else {
            Vec::new()
        };
        ratio_key.sort_unstable();
        // The cache key reserves an empty vector for unrestricted access. An empty
        // intersection of the key and plan is the opposite and needs no lookup.
        let allowed_models = match auth.effective_model_allowlist() {
            Some(allowed) if allowed.is_empty() => return Arc::from([]),
            Some(allowed) => allowed,
            None => Vec::new(),
        };
        let policy = Policy {
            groups: auth.effective_groups,
            ceiling: auth.max_multiplier,
            allowed: allowed_models,
            redirects: auth
                .model_redirects
                .iter()
                .chain(global)
                .filter(|rule| rule.request_kind.is_none())
                .map(|rule| (rule.pattern().to_owned(), rule.replace().to_owned()))
                .collect(),
            ratio_key,
        };
        if let Some(cached) = self.views.get(&policy) {
            return Arc::clone(&cached);
        }
        let build = |policy: &Policy| {
            let groups = policy.groups.as_deref();
            let allowed: HashSet<&str> = policy.allowed.iter().map(String::as_str).collect();
            self.models
                .iter()
                .filter_map(|source| {
                    let redirect = redirect_target(&source.id, &auth.model_redirects, None)
                        .or_else(|| redirect_target(&source.id, global, None));
                    let target = match redirect {
                        // A catch-all redirect must not enumerate names from unrelated groups.
                        Some(id) if source.eligible(groups, None, group_ratios) => self.get(id)?,
                        Some(_) => return None,
                        None => source,
                    };
                    if (!allowed.is_empty() && !allowed.contains(target.id.as_ref()))
                        || !target.eligible(groups, policy.ceiling, group_ratios)
                    {
                        return None;
                    }
                    Some(VisibleModel {
                        id: Arc::clone(&source.id),
                        target: Arc::clone(&target.id),
                    })
                })
                .collect::<Arc<[_]>>()
        };
        const MAX_VIEWS: usize = 128;
        if self.views.len() >= MAX_VIEWS {
            return build(&policy);
        }
        match self.views.entry(policy) {
            Entry::Occupied(entry) => Arc::clone(entry.get()),
            Entry::Vacant(entry) => {
                let models = build(entry.key());
                entry.insert(Arc::clone(&models));
                models
            }
        }
    }
}
