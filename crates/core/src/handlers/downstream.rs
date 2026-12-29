//! The protocols that a client can speak.

use crate::config::ProviderType;
use crate::urp::Protocol;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DownstreamProtocol {
    Urp,
    Responses,
    ChatCompletions,
    AnthropicMessages,
    Gemini,
    Images,
}

impl DownstreamProtocol {
    /// Whether both speak the same wire protocol. Another Monoize passes on whatever its own client
    /// or upstream speaks.
    pub(crate) fn is_same_family(self, upstream: ProviderType) -> bool {
        match self.wire() {
            None => true,
            client => upstream == ProviderType::Urp || upstream.wire() == client,
        }
    }

    /// The wire protocol. `None` for another Monoize, which speaks URP itself.
    pub(crate) fn wire(self) -> Option<Protocol> {
        match self {
            Self::Urp => None,
            Self::Responses => Some(Protocol::Responses),
            Self::ChatCompletions => Some(Protocol::ChatCompletion),
            Self::AnthropicMessages => Some(Protocol::Messages),
            Self::Gemini => Some(Protocol::Gemini),
            Self::Images => Some(Protocol::OpenaiImage),
        }
    }
}
