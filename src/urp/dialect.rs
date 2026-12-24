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
