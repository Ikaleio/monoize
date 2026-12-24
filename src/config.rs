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
    Urp,
    Responses,
    ChatCompletion,
    Messages,
    Gemini,
    OpenaiImage,
    OpenrouterImage,
    Replicate,
    SystemOne,
    OpenaiDecisions,
    OpenrouterDecisions,
}

impl ProviderType {
    /// The protocol that the upstream speaks. `None` for another Monoize and for a decision API.
    pub fn wire(self) -> Option<crate::urp::Protocol> {
        use crate::urp::Protocol;
        match self {
            Self::Responses => Some(Protocol::Responses),
            Self::ChatCompletion => Some(Protocol::ChatCompletion),
            Self::Messages => Some(Protocol::Messages),
            Self::Gemini => Some(Protocol::Gemini),
            Self::OpenaiImage => Some(Protocol::OpenaiImage),
            Self::OpenrouterImage => Some(Protocol::OpenrouterImage),
            Self::Replicate => Some(Protocol::Replicate),
            Self::Urp | Self::SystemOne | Self::OpenaiDecisions | Self::OpenrouterDecisions => None,
        }
    }

    #[allow(
        clippy::should_implement_trait,
        reason = "Database decoding needs an optional match for the stored API type"
    )]
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "urp" => Some(Self::Urp),
            "responses" => Some(Self::Responses),
            "chat_completion" => Some(Self::ChatCompletion),
            "messages" => Some(Self::Messages),
            "gemini" => Some(Self::Gemini),
            "openai_image" => Some(Self::OpenaiImage),
            "openrouter_image" => Some(Self::OpenrouterImage),
            "replicate" => Some(Self::Replicate),
            "system_one" => Some(Self::SystemOne),
            "openai_decisions" => Some(Self::OpenaiDecisions),
            "openrouter_decisions" => Some(Self::OpenrouterDecisions),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Urp => "urp",
            Self::Responses => "responses",
            Self::ChatCompletion => "chat_completion",
            Self::Messages => "messages",
            Self::Gemini => "gemini",
            Self::OpenaiImage => "openai_image",
            Self::OpenrouterImage => "openrouter_image",
            Self::Replicate => "replicate",
            Self::SystemOne => "system_one",
            Self::OpenaiDecisions => "openai_decisions",
            Self::OpenrouterDecisions => "openrouter_decisions",
        }
    }

    /// The wire format for decisions. Gemini has one next to its other endpoints.
    pub fn decision_format(self) -> Option<crate::decision::DecisionFormat> {
        use crate::decision::DecisionFormat;
        match self {
            Self::SystemOne => Some(DecisionFormat::SystemOne),
            Self::OpenaiDecisions => Some(DecisionFormat::OpenaiDecisions),
            Self::OpenrouterDecisions => Some(DecisionFormat::OpenrouterDecisions),
            Self::Gemini => Some(DecisionFormat::Gemini),
            _ => None,
        }
    }

    /// Whether an upstream of this type serves nothing but decisions.
    pub fn is_decision_only(self) -> bool {
        matches!(
            self,
            Self::SystemOne | Self::OpenaiDecisions | Self::OpenrouterDecisions
        )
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
