use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelRedirectRule {
    pub pattern: String,
    pub replace: String,
}

#[derive(Debug, Clone)]
pub struct CompiledModelRedirectRule {
    regex: regex::Regex,
    replace: String,
}

impl CompiledModelRedirectRule {
    pub(crate) fn pattern(&self) -> &str {
        self.regex.as_str()
    }

    pub(crate) fn is_match(&self, model: &str) -> bool {
        self.regex.is_match(model)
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
            })
        })
        .collect()
}

pub fn validate_model_redirects(rules: &[ModelRedirectRule]) -> Result<(), String> {
    compile_model_redirects(rules).map(|_| ())
}
