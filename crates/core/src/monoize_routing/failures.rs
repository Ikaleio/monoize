use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetryableFailureClass {
    RateLimited,
    Transient,
    Persistent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailureClassificationRule {
    pub status_codes: Vec<u16>,
    pub keyword: String,
    pub class: RetryableFailureClass,
}

/// CFG-4b defaults, in order: key-level relay conditions whose HTTP status
/// would otherwise classify as Transient or RateLimited.
const DEFAULT_PERSISTENT_RULES: [(Option<u16>, &str); 9] = [
    (Some(503), "no available account"),
    (None, "no credits remaining"),
    (Some(503), "no available gemini accounts"),
    (Some(503), "no available openai accounts"),
    (Some(503), "no available grok accounts"),
    (Some(503), "no available compatible accounts"),
    (Some(502), "upstream authentication failed"),
    (Some(502), "upstream access forbidden"),
    (Some(429), "额度已用完"),
];

pub fn default_failure_classification_rules() -> Vec<FailureClassificationRule> {
    DEFAULT_PERSISTENT_RULES
        .iter()
        .map(|&(status, keyword)| FailureClassificationRule {
            status_codes: status.into_iter().collect(),
            keyword: keyword.to_owned(),
            class: RetryableFailureClass::Persistent,
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompiledFailureRules(std::sync::Arc<[FailureClassificationRule]>);

impl Default for CompiledFailureRules {
    fn default() -> Self {
        Self::new(default_failure_classification_rules())
    }
}

impl CompiledFailureRules {
    pub fn new(mut rules: Vec<FailureClassificationRule>) -> Self {
        for rule in &mut rules {
            if rule.keyword.is_ascii() {
                rule.keyword.make_ascii_lowercase();
            } else {
                rule.keyword = simple_lowercase(&rule.keyword);
            }
        }
        Self(rules.into())
    }

    pub(crate) fn classify(
        &self,
        http_status: Option<u16>,
        fields: [Option<&str>; 3],
    ) -> Option<RetryableFailureClass> {
        let mut lowered_fields = [const { std::cell::OnceCell::new() }; 3];
        self.0.iter().find_map(|rule| {
            (rule.status_codes.is_empty()
                || http_status.is_some_and(|status| rule.status_codes.contains(&status)))
            .then_some(())?;
            fields
                .iter()
                .zip(&mut lowered_fields)
                .any(|(field, lowered)| {
                    let Some(field) = field else {
                        return false;
                    };
                    lowered
                        .get_or_init(|| {
                            if field
                                .bytes()
                                .all(|byte| byte.is_ascii() && !byte.is_ascii_uppercase())
                            {
                                std::borrow::Cow::<str>::Borrowed(field)
                            } else {
                                std::borrow::Cow::Owned(simple_lowercase(field))
                            }
                        })
                        .contains(&rule.keyword)
                })
                .then_some(rule.class)
        })
    }
}

fn simple_lowercase(text: &str) -> String {
    // U+0130 is the only unconditional full lowercase expansion: its simple mapping is 'i'.
    text.chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect()
}
