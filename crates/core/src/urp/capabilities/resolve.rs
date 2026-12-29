use super::{
    CapabilityPatch, ModelAliasRule, ModelCapabilityRule, ParsedModelId, ResolvedModelCapabilities,
    ScopedCapabilityOverride, builtin::protocol_baseline, builtin_capability_rules,
    normalize::normalize_with_sorted_aliases,
};
use crate::urp::{ChatDialect, Protocol};
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CapabilityResolution {
    pub parsed: ParsedModelId,
    #[serde(default)]
    pub matched_rule_ids: Vec<String>,
    pub capabilities: ResolvedModelCapabilities,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CapabilityCatalog {
    #[serde(default, deserialize_with = "deserialize_rules")]
    rules: Vec<ModelCapabilityRule>,
    #[serde(default, deserialize_with = "deserialize_aliases")]
    aliases: Vec<ModelAliasRule>,
}

impl CapabilityCatalog {
    /// Load the built-in capability rules without aliases.
    pub fn builtin() -> Self {
        Self::with_overrides(Vec::new(), Vec::new())
    }

    /// Replace built-in rules with same-ID database rows, including disabled rows.
    pub fn with_overrides(
        db_rules: Vec<ModelCapabilityRule>,
        mut db_aliases: Vec<ModelAliasRule>,
    ) -> Self {
        let mut rules = builtin_capability_rules();
        let builtin_count = rules.len();
        for rule in db_rules {
            if let Some(builtin) = rules[..builtin_count]
                .iter_mut()
                .find(|builtin| builtin.id == rule.id)
            {
                *builtin = rule;
            } else {
                rules.push(rule);
            }
        }
        sort_rules(&mut rules);
        sort_aliases(&mut db_aliases);
        Self {
            rules,
            aliases: db_aliases,
        }
    }

    /// Apply request-level policy in routing order, from global to provider to channel.
    pub(crate) fn resolve_for_channel(
        &self,
        protocol: Option<Protocol>,
        dialect: Option<ChatDialect>,
        upstream: &str,
        logical: &str,
        overrides: [&[ScopedCapabilityOverride]; 2],
        channel: Option<&CapabilityPatch>,
    ) -> CapabilityResolution {
        let mut resolution = self.resolve_inner(protocol, dialect, upstream, None, false);
        let caps = &mut resolution.capabilities;
        for rules in overrides {
            caps.apply_scoped_overrides(rules, logical);
        }
        if let Some(patch) = channel {
            caps.apply_patch(patch);
        }
        resolution
    }

    pub fn resolve(
        &self,
        protocol: Option<Protocol>,
        dialect: Option<ChatDialect>,
        upstream_model: &str,
        channel_override: Option<&CapabilityPatch>,
    ) -> CapabilityResolution {
        self.resolve_inner(protocol, dialect, upstream_model, channel_override, true)
    }

    fn resolve_inner(
        &self,
        protocol: Option<Protocol>,
        dialect: Option<ChatDialect>,
        upstream_model: &str,
        channel_override: Option<&CapabilityPatch>,
        trace: bool,
    ) -> CapabilityResolution {
        let parsed = normalize_with_sorted_aliases(upstream_model, &self.aliases);
        let (mut capabilities, mut efforts) = protocol_baseline(protocol, dialect);
        let (mut matched_rule_ids, mut sizes) = (Vec::new(), &[][..]);
        for rule in &self.rules {
            if !rule.enabled || !rule.matcher.matches(protocol, dialect, &parsed) {
                continue;
            }
            if trace {
                matched_rule_ids.push(rule.id.clone());
            }
            rule.patch.apply_scalars_to(&mut capabilities);
            // Only the last matching list is needed in the result.
            if let Some(list) = rule.patch.supported_efforts.as_deref() {
                efforts = list;
                capabilities.declared.restrict_efforts = !rule.id.starts_with("builtin:");
            }
            if let Some(list) = rule.patch.image_sizes.as_deref() {
                sizes = list;
            }
        }
        if let Some(patch) = channel_override {
            patch.apply_scalars_to(&mut capabilities);
            efforts = patch.supported_efforts.as_deref().unwrap_or(efforts);
            sizes = patch.image_sizes.as_deref().unwrap_or(sizes);
        }
        capabilities.supported_efforts = efforts.to_vec();
        capabilities.image_sizes = sizes.to_vec();
        CapabilityResolution {
            parsed,
            matched_rule_ids,
            capabilities,
        }
    }
}

impl ResolvedModelCapabilities {
    pub fn apply_patch(&mut self, patch: &CapabilityPatch) {
        patch.apply_scalars_to(self);
        if let Some(efforts) = &patch.supported_efforts {
            self.supported_efforts.clone_from(efforts);
            self.declared.restrict_efforts = true;
        }
        if let Some(sizes) = &patch.image_sizes {
            self.image_sizes.clone_from(sizes);
        }
    }

    pub fn apply_scoped_overrides(&mut self, overrides: &[ScopedCapabilityOverride], model: &str) {
        for entry in overrides {
            if entry.matches_model(model) {
                self.apply_patch(&entry.patch);
            }
        }
    }
}

fn sort_rules(rules: &mut [ModelCapabilityRule]) {
    rules.sort_unstable_by(|a, b| {
        (a.priority, a.matcher.specificity(), &a.id).cmp(&(
            b.priority,
            b.matcher.specificity(),
            &b.id,
        ))
    });
}

fn sort_aliases(aliases: &mut [ModelAliasRule]) {
    aliases.sort_unstable_by(|a, b| (a.priority, &a.id).cmp(&(b.priority, &b.id)));
}

fn deserialize_rules<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<ModelCapabilityRule>, D::Error> {
    let mut rules = Vec::deserialize(deserializer)?;
    sort_rules(&mut rules);
    Ok(rules)
}

fn deserialize_aliases<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<ModelAliasRule>, D::Error> {
    let mut aliases = Vec::deserialize(deserializer)?;
    sort_aliases(&mut aliases);
    Ok(aliases)
}
