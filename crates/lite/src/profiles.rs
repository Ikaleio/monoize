use super::config::{LiteConfig, LiteUpstreamConfig, ordered_pairs, read_config};
use super::edit;
use monoize_core::media::MediaPolicy;
use monoize_core::monoize_routing::redirects::ModelRedirectRule;
use monoize_core::transforms::legacy::{
    lower_legacy_transform_rules, validate_capability_overrides, validate_downstream_wire,
};
use monoize_core::transforms::{self, TransformRuleConfig};
use monoize_core::urp::{
    capabilities::{ModelAliasRule, ModelCapabilityRule, ScopedCapabilityOverride},
    compat::wire::DownstreamWireOptions,
};
use serde::{Deserialize, Deserializer};
use std::collections::HashMap;
use std::io::Write;
use std::path::Path;

#[derive(Deserialize)]
#[serde(untagged)]
enum RedirectSpec {
    Table(toml::Table),
    Rules(Vec<ModelRedirectRule>),
}

pub(super) fn deserialize_redirects<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<ModelRedirectRule>, D::Error> {
    match RedirectSpec::deserialize(deserializer)? {
        RedirectSpec::Rules(rules) => Ok(rules),
        // Tables use model globs; the array form accepts Monoize's native regex rules.
        RedirectSpec::Table(table) => ordered_pairs(table)
            .map(|entry| {
                let (glob, replace) = entry.map_err(serde::de::Error::custom)?;
                let pattern = regex::escape(&glob)
                    .replace(r"\*", ".*")
                    .replace(r"\?", ".");
                Ok(ModelRedirectRule {
                    pattern,
                    replace,
                    request_kind: None,
                })
            })
            .collect(),
    }
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct LitePolicy {
    #[serde(deserialize_with = "deserialize_redirects")]
    pub redirects: Vec<ModelRedirectRule>,
    pub advertise_models: Option<Vec<String>>,
    pub codex_models: Option<Vec<String>>,
    pub media_policy: Option<MediaPolicy>,
    pub downstream_wire: Option<DownstreamWireOptions>,
    pub capability_overrides: Vec<ScopedCapabilityOverride>,
    pub transforms: Vec<TransformRuleConfig>,
    pub capability_rules: Option<Vec<ModelCapabilityRule>>,
    pub model_aliases: Option<Vec<ModelAliasRule>>,
}

#[derive(Deserialize)]
pub(super) struct LiteProfileConfig {
    use_upstreams: Option<Vec<String>>,
    upstreams: Option<Vec<LiteUpstreamConfig>>,
    #[serde(flatten)]
    policy: LitePolicy,
}

impl LitePolicy {
    fn overlay(mut self, mut profile: Self) -> Self {
        profile.redirects.append(&mut self.redirects);
        profile.transforms.append(&mut self.transforms);
        // Redirects are first-match; scoped capability patches are last-match.
        self.capability_overrides
            .append(&mut profile.capability_overrides);
        profile.capability_overrides = self.capability_overrides;
        profile.media_policy = profile.media_policy.or(self.media_policy);
        profile.downstream_wire = profile.downstream_wire.or(self.downstream_wire);
        profile.advertise_models = profile.advertise_models.or(self.advertise_models);
        profile.codex_models = profile.codex_models.or(self.codex_models);
        profile.capability_rules = profile.capability_rules.or(self.capability_rules);
        profile.model_aliases = profile.model_aliases.or(self.model_aliases);
        profile
    }

    pub fn validate(&mut self) -> Result<(), String> {
        for name in self.advertise_models.iter().flatten() {
            if name.trim().is_empty() || name.contains(['*', '?']) {
                return Err("advertise_models must contain exact model names".into());
            }
        }
        for rule in self.capability_rules.iter().flatten() {
            rule.validate()
                .map_err(|(_, message)| format!("capability_rules '{}': {message}", rule.id))?;
        }
        for rule in self.model_aliases.iter().flatten() {
            rule.validate()
                .map_err(|e| format!("model_aliases '{}': {e}", rule.id))?;
        }
        prepare_policy(
            &mut self.transforms,
            self.media_policy.get_or_insert_default(),
            self.downstream_wire.get_or_insert_default(),
            &mut self.capability_overrides,
        )
    }
}

pub(super) fn prepare_policy(
    transforms: &mut Vec<TransformRuleConfig>,
    media: &mut MediaPolicy,
    wire: &mut DownstreamWireOptions,
    overrides: &mut Vec<ScopedCapabilityOverride>,
) -> Result<(), String> {
    lower_legacy_transform_rules(transforms, media, wire, overrides)?;
    validate_downstream_wire(wire)?;
    validate_capability_overrides(overrides)?;
    for rule in transforms.iter_mut().filter(|rule| rule.enabled) {
        let name = &rule.transform;
        let known =
            transforms::definition(name).ok_or_else(|| format!("unknown transform '{name}'"))?;
        if !known.phases.contains(&rule.phase) {
            return Err(format!("unsupported phase for transform '{name}'"));
        }
        (known.compile)(rule.phase, rule.config.clone())
            .map_err(|error| format!("transform '{name}': {error}"))?;
    }
    Ok(())
}

impl LiteConfig {
    pub(super) fn apply_profile(&mut self) -> Result<(), String> {
        let Some(name) = &self.active_profile else {
            return Ok(());
        };
        let profile = self
            .profiles
            .remove(name)
            .ok_or_else(|| format!("unknown profile '{name}'"))?;
        match (profile.upstreams, profile.use_upstreams) {
            (Some(_), Some(_)) => return Err("choose either upstreams or use_upstreams".into()),
            (Some(inline), None) => self.upstreams = inline,
            (None, Some(ids)) => {
                let mut available = HashMap::with_capacity(self.upstreams.len());
                for upstream in self.upstreams.drain(..) {
                    if available.insert(upstream.id.clone(), upstream).is_some() {
                        return Err("duplicate upstream id".into());
                    }
                }
                for id in ids {
                    let upstream = available.remove(&id).ok_or_else(|| {
                        format!("profile '{name}': unknown or repeated upstream '{id}'")
                    })?;
                    self.upstreams.push(upstream);
                }
            }
            (None, None) => {}
        }
        self.policy = std::mem::take(&mut self.policy).overlay(profile.policy);
        Ok(())
    }
}

pub struct LiteProfileSummary {
    pub name: String,
    pub active: bool,
    pub upstreams: Vec<String>,
    pub redirect_count: usize,
}

/// List selectable profiles in file order, including inherited redirects.
pub fn list_profiles(path: &Path) -> Result<Vec<LiteProfileSummary>, String> {
    let source = read_config(path)?;
    let config = LiteConfig::parse(&source)?;
    let doc = edit::document(&source).map_err(|e| e.message)?;
    Ok(edit::profiles(doc.as_table())
        .into_iter()
        .map(|p| LiteProfileSummary {
            active: config.active_profile.as_ref() == Some(&p.name),
            redirect_count: config.policy.redirects.len()
                + config.profiles[&p.name].policy.redirects.len(),
            name: p.name,
            upstreams: p.providers,
        })
        .collect())
}

/// Activate a profile with the same validation and atomic write as the desktop editor.
pub fn switch_active_profile(path: &Path, profile: &str) -> Result<(), String> {
    let current = edit::load(path);
    edit::save(path, &current.view, |doc, _| {
        edit::activate(doc, Some(profile));
        Ok(edit::Expected::Other)
    })
    .map(|_| ())
    .map_err(|e| e.message)
}

pub(super) fn write_config(path: &Path, source: &str, replace: bool) -> Result<(), String> {
    write_checked(path, source, replace, || Ok(())).map_err(|e| e.message)
}

pub(super) fn write_checked(
    path: &Path,
    source: &str,
    replace: bool,
    check: impl FnOnce() -> Result<(), edit::Error>,
) -> Result<(), edit::Error> {
    let failed = |e: std::io::Error| {
        super::edit::error(edit::ErrorCode::File, format!("{}: {e}", path.display()))
    };
    let path =
        super::files::resolve(&std::path::absolute(path).map_err(failed)?).map_err(failed)?;
    let prepare = || -> std::io::Result<tempfile::NamedTempFile> {
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(parent)?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        // A saved configuration can acquire an inline credential at any time.
        #[cfg(unix)]
        file.as_file()
            .set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        file.write_all(source.as_bytes())?;
        file.as_file().sync_all()?;
        Ok(file)
    };
    let file = prepare().map_err(failed)?;
    check()?;
    if replace {
        file.persist(path).map_err(|e| failed(e.error))?;
    } else {
        file.persist_noclobber(path).map_err(|e| failed(e.error))?;
    }
    Ok(())
}
