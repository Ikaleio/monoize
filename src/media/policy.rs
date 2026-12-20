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

fn active<'a, T>(rule: &'a Option<ScopedMediaRule<T>>, model: &str) -> Option<&'a T> {
    let rule = rule.as_ref()?;
    (rule.enabled
        && rule
            .models
            .as_deref()
            .is_none_or(|patterns| matches_model(patterns, model)))
    .then_some(&rule.config)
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

    fn overrides(&self, model: &str) -> impl Iterator<Item = &ScopedMediaOverride> {
        self.model_overrides
            .iter()
            .filter(move |rule| rule.enabled && matches_model(&rule.models, model))
    }

    pub(super) fn input_rules(&self, model: &str) -> impl Iterator<Item = Rules<'_>> {
        std::iter::once((
            active(&self.resolve_input_urls, model),
            active(&self.compress_input, model),
        ))
        .chain(self.overrides(model).map(|rule| {
            (
                rule.resolve_input_urls.as_ref(),
                rule.compress_input.as_ref(),
            )
        }))
    }

    pub(super) fn output_rules(&self, model: &str) -> impl Iterator<Item = Rules<'_>> {
        std::iter::once((
            active(&self.resolve_output_urls, model),
            active(&self.compress_output, model),
        ))
        .chain(self.overrides(model).map(|rule| {
            (
                rule.resolve_output_urls.as_ref(),
                rule.compress_output.as_ref(),
            )
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::MediaPolicy;
    use crate::media::ResponseMediaStream;
    use serde_json::json;

    #[test]
    fn disabled_and_empty_scopes_do_not_activate_response_processing() {
        let policy: MediaPolicy = serde_json::from_value(json!({
            "resolve_output_urls": {"models": []},
            "compress_output": {"enabled": false},
            "model_overrides": [
                {"models": ["*"], "enabled": false, "compress_output": {}},
                {"models": ["Vision-?"], "resolve_output_urls": {"roles": ["assistant"]}}
            ]
        }))
        .unwrap();
        assert!(!ResponseMediaStream::new(&[&policy], "vision-1").has_work());
        assert!(ResponseMediaStream::new(&[&policy], "Vision-1").has_work());
    }
}
