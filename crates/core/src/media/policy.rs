use super::{ImageCompressConfig, UrlResolveConfig};
use crate::glob::case_sensitive_glob_match;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaPolicy {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compress_input: Option<ScopedMediaRule<ImageCompressConfig>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compress_output: Option<ScopedMediaRule<ImageCompressConfig>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolve_input_urls: Option<ScopedMediaRule<UrlResolveConfig>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolve_output_urls: Option<ScopedMediaRule<UrlResolveConfig>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub model_overrides: Vec<ScopedMediaOverride>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScopedMediaOverride {
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    pub models: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compress_input: Option<ImageCompressConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compress_output: Option<ImageCompressConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolve_input_urls: Option<UrlResolveConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolve_output_urls: Option<UrlResolveConfig>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScopedMediaRule<T> {
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<Vec<String>>,
    #[serde(flatten)]
    pub config: T,
}

fn default_enabled() -> bool {
    true
}

fn matches_model(patterns: &[String], model: &str) -> bool {
    patterns
        .iter()
        .any(|pattern| case_sensitive_glob_match(pattern, model))
}

enum RulePatch<'a, T> {
    Inherit,
    Disable,
    Set(&'a T),
}

fn rule_patch<'a, T>(rule: &'a Option<ScopedMediaRule<T>>, model: &str) -> RulePatch<'a, T> {
    let Some(rule) = rule.as_ref() else {
        return RulePatch::Inherit;
    };
    if !rule
        .models
        .as_deref()
        .is_none_or(|patterns| matches_model(patterns, model))
    {
        return RulePatch::Inherit;
    }
    if rule.enabled {
        RulePatch::Set(&rule.config)
    } else {
        RulePatch::Disable
    }
}

fn apply_patch<'a, T>(slot: &mut Option<&'a T>, patch: RulePatch<'a, T>) {
    match patch {
        RulePatch::Inherit => {}
        RulePatch::Disable => *slot = None,
        RulePatch::Set(config) => *slot = Some(config),
    }
}

pub(super) type Rules<'a> = (
    Option<&'a UrlResolveConfig>,
    Option<&'a ImageCompressConfig>,
);

impl MediaPolicy {
    pub fn is_empty(&self) -> bool {
        self.compress_input.is_none()
            && self.compress_output.is_none()
            && self.resolve_input_urls.is_none()
            && self.resolve_output_urls.is_none()
            && self.model_overrides.is_empty()
    }

    pub fn has_input_rules(&self) -> bool {
        self.compress_input.is_some()
            || self.resolve_input_urls.is_some()
            || self
                .model_overrides
                .iter()
                .any(|rule| rule.compress_input.is_some() || rule.resolve_input_urls.is_some())
    }

    pub fn has_output_rules(&self) -> bool {
        self.compress_output.is_some()
            || self.resolve_output_urls.is_some()
            || self
                .model_overrides
                .iter()
                .any(|rule| rule.compress_output.is_some() || rule.resolve_output_urls.is_some())
    }

    pub fn clear_input(&mut self) {
        self.compress_input = None;
        self.resolve_input_urls = None;
        self.model_overrides.retain_mut(|rule| {
            rule.compress_input = None;
            rule.resolve_input_urls = None;
            rule.compress_output.is_some() || rule.resolve_output_urls.is_some()
        });
    }

    pub fn clear_output(&mut self) {
        self.compress_output = None;
        self.resolve_output_urls = None;
        self.model_overrides.retain_mut(|rule| {
            rule.compress_output = None;
            rule.resolve_output_urls = None;
            rule.compress_input.is_some() || rule.resolve_input_urls.is_some()
        });
    }

    pub fn resolve_input_layers<'a>(policies: &[&'a Self], model: &str) -> Rules<'a> {
        Self::resolve_layers(
            policies,
            model,
            |p| {
                (
                    rule_patch(&p.resolve_input_urls, model),
                    rule_patch(&p.compress_input, model),
                )
            },
            |r| (r.resolve_input_urls.as_ref(), r.compress_input.as_ref()),
        )
    }

    pub fn resolve_output_layers<'a>(policies: &[&'a Self], model: &str) -> Rules<'a> {
        Self::resolve_layers(
            policies,
            model,
            |p| {
                (
                    rule_patch(&p.resolve_output_urls, model),
                    rule_patch(&p.compress_output, model),
                )
            },
            |r| (r.resolve_output_urls.as_ref(), r.compress_output.as_ref()),
        )
    }

    fn resolve_layers<'a>(
        policies: &[&'a Self],
        model: &str,
        base: impl Fn(
            &'a Self,
        ) -> (
            RulePatch<'a, UrlResolveConfig>,
            RulePatch<'a, ImageCompressConfig>,
        ),
        scoped: impl Fn(&'a ScopedMediaOverride) -> Rules<'a>,
    ) -> Rules<'a> {
        let mut resolved = (None, None);
        for &policy in policies {
            let (resolve_patch, compress_patch) = base(policy);
            apply_patch(&mut resolved.0, resolve_patch);
            apply_patch(&mut resolved.1, compress_patch);
            for rule in &policy.model_overrides {
                if rule.enabled && matches_model(&rule.models, model) {
                    let (resolve, compress) = scoped(rule);
                    resolved = (resolve.or(resolved.0), compress.or(resolved.1));
                }
            }
        }
        resolved
    }
}
