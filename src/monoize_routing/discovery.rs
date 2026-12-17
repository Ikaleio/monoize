use super::types::MonoizeModelEntry;
use crate::auth::AuthResult;
use crate::exact_decimal::Multiplier;
use crate::users::CompiledModelRedirectRule;
use dashmap::DashMap;
use dashmap::mapref::entry::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

/// Redirects are a single ordered rewrite, not a chain of aliases.
pub(crate) fn redirect_target<'a>(
    model: &str,
    rules: &'a [CompiledModelRedirectRule],
) -> Option<&'a str> {
    rules
        .iter()
        .find(|rule| rule.is_match(model))
        .map(|rule| rule.replace())
}

pub(crate) struct VisibleModel {
    pub id: Arc<str>,
    pub target: Arc<str>,
}

struct IndexedModel {
    id: Arc<str>,
    minimum: Multiplier,
    groups: HashMap<Arc<str>, Multiplier>,
}

impl IndexedModel {
    fn eligible(&self, groups: Option<&[String]>, ceiling: Option<Multiplier>) -> bool {
        let fits = |cost: &Multiplier| ceiling.is_none_or(|max| *cost <= max);
        match groups {
            None => fits(&self.minimum),
            Some(groups) => groups
                .iter()
                .any(|g| self.groups.get(g.as_str()).is_some_and(fits)),
        }
    }
}

// Cache by effective policy, not key ID: subscriptions can change independently of the key.
#[derive(PartialEq, Eq, Hash)]
struct Policy {
    groups: Option<Vec<String>>,
    ceiling: Option<Multiplier>,
    allowed: Vec<String>,
    redirects: Vec<(String, String)>,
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
            for (id, entry) in entries {
                let cost = entry.multiplier;
                let model = models.entry(id).or_insert_with(|| IndexedModel {
                    id: Arc::from(id.as_str()),
                    minimum: cost,
                    groups: HashMap::new(),
                });
                model.minimum = model.minimum.min(cost);
                for group in &groups {
                    let minimum = model.groups.entry(Arc::clone(group)).or_insert(cost);
                    *minimum = (*minimum).min(cost);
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

    pub(super) fn names(&self) -> Vec<String> {
        self.models.iter().map(|m| m.id.to_string()).collect()
    }

    pub(crate) fn visible(
        &self,
        auth: AuthResult,
        global: &[CompiledModelRedirectRule],
    ) -> Arc<[VisibleModel]> {
        let policy = Policy {
            groups: auth.effective_groups,
            ceiling: auth.max_multiplier,
            allowed: if auth.model_limits_enabled {
                auth.model_limits
            } else {
                Vec::new()
            },
            redirects: auth
                .model_redirects
                .iter()
                .chain(global)
                .map(|rule| (rule.pattern().to_owned(), rule.replace().to_owned()))
                .collect(),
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
                    let redirect = redirect_target(&source.id, &auth.model_redirects)
                        .or_else(|| redirect_target(&source.id, global));
                    let target = match redirect {
                        // A catch-all redirect must not enumerate names from unrelated groups.
                        Some(id) if source.eligible(groups, None) => self.get(id)?,
                        Some(_) => return None,
                        None => source,
                    };
                    if (!allowed.is_empty() && !allowed.contains(target.id.as_ref()))
                        || !target.eligible(groups, policy.ceiling)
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
        // The enclosing routing snapshot owns the cache and drops it on invalidation or expiry.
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
