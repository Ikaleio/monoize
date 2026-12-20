use super::{MonoizeChannel, ProviderType};
use crate::monoize_routing::{CountTokensProtocol, ResponsesOptions};
use crate::urp::encode::openai_chat::ChatDialect;

/// AT-4: the set of effective API types that an endpoint may route to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RouteSurface {
    /// Generation and embeddings.
    Generation,
    Compact,
    /// Token counting, which only `messages` and `gemini` attempts serve (DMC2).
    CountTokens,
    /// `/v1/systemone` and `/v1/decisions`.
    Decision,
}

impl RouteSurface {
    // Filter and build against the same protocol. A multi-protocol upstream
    // may handle counts natively without changing its generation transport.
    pub(super) fn select(
        self,
        channel: &MonoizeChannel,
        model: &str,
    ) -> (ProviderType, Option<ChatDialect>, ResponsesOptions) {
        let selected = channel.effective_api_type(model);
        if self != Self::CountTokens || selected.0 != ProviderType::Responses {
            return selected;
        }
        let native = match selected.2.count_tokens_via {
            Some(CountTokensProtocol::Gemini) => ProviderType::Gemini,
            Some(CountTokensProtocol::Messages) => ProviderType::Messages,
            None => return selected,
        };
        (native, None, ResponsesOptions::default())
    }

    pub(super) fn admits(self, provider_type: ProviderType) -> bool {
        match self {
            Self::Generation => provider_type.decision_format().is_none(),
            Self::Compact => provider_type == ProviderType::Responses,
            Self::CountTokens => {
                matches!(provider_type, ProviderType::Messages | ProviderType::Gemini)
            }
            Self::Decision => provider_type.decision_format().is_some(),
        }
    }
}
