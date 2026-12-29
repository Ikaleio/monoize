use serde::{Deserialize, Serialize};

/// The vendor behind a Chat endpoint, which an operator sets on the channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatDialect {
    OpenAi,
    DeepSeek,
    OpenRouter,
    Vercel,
    Generic,
}

impl ChatDialect {
    /// Whether the dialect runs a native provider tool of this name.
    pub(crate) fn runs(self, name: &str) -> bool {
        let vendor = name.split([':', '_']).next();
        match self {
            Self::Generic => true,
            Self::DeepSeek => vendor == Some("deepseek"),
            Self::Vercel => vendor == Some("vercel"),
            Self::OpenRouter => !matches!(vendor, Some("deepseek" | "vercel")),
            Self::OpenAi => false,
        }
    }

    #[allow(
        clippy::should_implement_trait,
        reason = "Unknown channel dialects are optional, not parse errors"
    )]
    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "openai" => Some(Self::OpenAi),
            "deepseek" => Some(Self::DeepSeek),
            "openrouter" => Some(Self::OpenRouter),
            "vercel" => Some(Self::Vercel),
            "generic" => Some(Self::Generic),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::DeepSeek => "deepseek",
            Self::OpenRouter => "openrouter",
            Self::Vercel => "vercel",
            Self::Generic => "generic",
        }
    }
}
