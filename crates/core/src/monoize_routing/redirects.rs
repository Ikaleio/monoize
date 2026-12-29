use serde::{Deserialize, Serialize};

/// An explicit work signal from the incoming protocol, never inferred from a prompt.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RequestKind {
    Auxiliary,
    Subagent,
    Compaction,
    Title,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelRedirectRule {
    pub pattern: String,
    pub replace: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_kind: Option<RequestKind>,
}

#[derive(Debug, Clone)]
pub struct CompiledModelRedirectRule {
    regex: regex::Regex,
    replace: String,
    pub(crate) request_kind: Option<RequestKind>,
}

impl CompiledModelRedirectRule {
    pub(crate) fn pattern(&self) -> &str {
        self.regex.as_str()
    }

    /// Discovery and ordinary requests have no special kind.
    pub fn matches(&self, model: &str, kind: Option<RequestKind>) -> bool {
        (self.request_kind.is_none() || self.request_kind == kind) && self.regex.is_match(model)
    }

    pub(crate) fn replace(&self) -> &str {
        &self.replace
    }
}

pub const MAX_MODEL_REDIRECT_PATTERN_BYTES: usize = 256;

pub fn compile_model_redirects(
    rules: &[ModelRedirectRule],
) -> Result<Vec<CompiledModelRedirectRule>, String> {
    if rules.len() > 32 {
        return Err("too many model redirect rules (max 32)".to_string());
    }

    rules
        .iter()
        .map(|rule| {
            if rule.pattern.trim().is_empty() {
                return Err("model redirect pattern must not be empty".to_string());
            }
            if rule.replace.trim().is_empty() {
                return Err("model redirect replace must not be empty".to_string());
            }
            if rule.pattern.len() > MAX_MODEL_REDIRECT_PATTERN_BYTES {
                return Err(format!(
                    "model redirect pattern exceeds {MAX_MODEL_REDIRECT_PATTERN_BYTES} bytes"
                ));
            }

            let regex = regex::Regex::new(&format!("^(?:{})$", rule.pattern))
                .map_err(|e| format!("invalid model redirect pattern: {e}"))?;
            Ok(CompiledModelRedirectRule {
                regex,
                replace: rule.replace.clone(),
                request_kind: rule.request_kind,
            })
        })
        .collect()
}

pub fn validate_model_redirects(rules: &[ModelRedirectRule]) -> Result<(), String> {
    compile_model_redirects(rules).map(|_| ())
}
