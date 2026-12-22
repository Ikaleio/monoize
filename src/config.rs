use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderConfig {
    pub id: String,
    #[serde(rename = "type")]
    pub provider_type: ProviderType,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub auth: Option<ProviderAuthConfig>,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderType {
    Responses,
    ChatCompletion,
    Messages,
    Gemini,
    OpenaiImage,
    OpenrouterImage,
    Replicate,
    SystemOne,
    OpenaiDecisions,
}

impl ProviderType {
    #[allow(
        clippy::should_implement_trait,
        reason = "Database decoding needs an optional match for the stored API type"
    )]
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "responses" => Some(Self::Responses),
            "chat_completion" => Some(Self::ChatCompletion),
            "messages" => Some(Self::Messages),
            "gemini" => Some(Self::Gemini),
            "openai_image" => Some(Self::OpenaiImage),
            "openrouter_image" => Some(Self::OpenrouterImage),
            "replicate" => Some(Self::Replicate),
            "system_one" => Some(Self::SystemOne),
            "openai_decisions" => Some(Self::OpenaiDecisions),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Responses => "responses",
            Self::ChatCompletion => "chat_completion",
            Self::Messages => "messages",
            Self::Gemini => "gemini",
            Self::OpenaiImage => "openai_image",
            Self::OpenrouterImage => "openrouter_image",
            Self::Replicate => "replicate",
            Self::SystemOne => "system_one",
            Self::OpenaiDecisions => "openai_decisions",
        }
    }

    /// Returns the decision wire format when this type targets a decision endpoint.
    pub fn decision_format(self) -> Option<crate::decision::DecisionFormat> {
        match self {
            Self::SystemOne => Some(crate::decision::DecisionFormat::SystemOne),
            Self::OpenaiDecisions => Some(crate::decision::DecisionFormat::OpenaiDecisions),
            Self::Gemini => Some(crate::decision::DecisionFormat::GeminiDecisions),
            _ => None,
        }
    }

    /// Returns true for dedicated decision-only channel types excluded from generation routing.
    pub fn is_decision_only(self) -> bool {
        matches!(self, Self::SystemOne | Self::OpenaiDecisions)
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderAuthConfig {
    #[serde(rename = "type")]
    pub auth_type: ProviderAuthType,
    pub value: String,
    #[serde(default)]
    pub header_name: Option<String>,
    #[serde(default)]
    pub query_name: Option<String>,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderAuthType {
    Bearer,
    Header,
    Query,
}
