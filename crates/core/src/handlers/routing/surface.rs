use super::{MonoizeChannel, ProviderType};
use crate::monoize_routing::{CountTokensProtocol, ResponsesDialect, ResponsesOptions};
use crate::urp::ChatDialect;

/// AT-4: the set of effective API types that an endpoint may route to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::handlers) enum RouteSurface {
    Generation,
    /// Keep configured channels until the required search has been matched to a route.
    RequiredSearch,
    /// `/v1/embeddings`, and `embedContent` of Gemini.
    Embeddings,
    /// `/v1/rerank`.
    Rerank,
    /// A native input counter, never a generation request.
    CountTokens,
    /// `/v1/systemone`, `/v1/decisions` and `/v1beta/decisions`.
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

    pub(super) fn admits(
        self,
        (provider_type, _, responses): (ProviderType, Option<ChatDialect>, ResponsesOptions),
    ) -> bool {
        match self {
            Self::Generation | Self::RequiredSearch => !provider_type.is_decision_only(),
            Self::Embeddings => matches!(
                provider_type,
                ProviderType::ChatCompletion
                    | ProviderType::Responses
                    | ProviderType::Gemini
                    | ProviderType::Urp
            ),
            Self::Rerank => matches!(
                provider_type,
                ProviderType::ChatCompletion | ProviderType::Responses | ProviderType::Urp
            ),
            Self::CountTokens => {
                matches!(provider_type, ProviderType::Messages | ProviderType::Gemini)
                    || (provider_type == ProviderType::Responses
                        && responses.dialect == ResponsesDialect::Standard)
            }
            Self::Decision => provider_type.decision_format().is_some(),
        }
    }
}
