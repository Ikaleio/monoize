use super::CapabilityPatch;
use crate::glob::case_sensitive_glob_match;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SystemRoleWire {
    System,
    Developer,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct EffortModelSuffixRule {
    pub pattern: String,
    pub suffix: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct CustomToolsLowering {
    /// `None` defaults to `["apply_patch"]`; `["*"]` lowers all custom tools.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub names: Option<Vec<String>>,
}

impl CustomToolsLowering {
    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        if self
            .names
            .as_ref()
            .is_some_and(|names| names.iter().any(String::is_empty))
        {
            return Err("names entries must be non-empty strings");
        }
        Ok(())
    }
}

pub(crate) fn validate_tool_name_aliases(
    aliases: &BTreeMap<String, String>,
) -> Result<(), &'static str> {
    for (idx, (original, alias)) in aliases.iter().enumerate() {
        if original.is_empty() || alias.is_empty() {
            return Err("alias keys and values must be non-empty strings");
        }
        if original == alias {
            return Err("an alias must differ from the original name");
        }
        if aliases.contains_key(alias) {
            return Err("an alias collides with an original tool name");
        }
        if aliases.values().take(idx).any(|prior| prior == alias) {
            return Err("an alias is mapped from more than one original name");
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ScopedCapabilityOverride {
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<Vec<String>>,
    #[serde(flatten)]
    pub patch: CapabilityPatch,
}

fn default_enabled() -> bool {
    true
}

impl ScopedCapabilityOverride {
    pub fn matches_model(&self, model: &str) -> bool {
        self.enabled
            && self.models.as_ref().is_none_or(|patterns| {
                patterns
                    .iter()
                    .any(|pattern| case_sensitive_glob_match(pattern, model))
            })
    }
}
