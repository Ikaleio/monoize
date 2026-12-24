//! A client request on its way through the gateway.

use crate::urp::Request;

/// The typed body, and what the gateway knows about the request besides it. No upstream, rule or
/// stored history may see the latter, so it is not a part of URP.
#[derive(Debug, Clone)]
pub(crate) struct Incoming {
    pub(crate) request: Request,
    /// The model name for the answer, when the client did not put it in the body.
    pub(crate) shown_model: Option<String>,
    pub(crate) history: Option<HistoryTurn>,
    /// Only a Messages upstream gets them.
    pub(crate) anthropic: AnthropicHeaders,
    /// The path of the Gemini client began with `/v1` instead of `/v1beta`.
    pub(crate) gemini_v1: bool,
    /// The Gemini client takes its stream as a JSON array.
    pub(crate) gemini_array: bool,
}

impl Incoming {
    pub(crate) fn new(request: Request) -> Self {
        Self {
            request,
            shown_model: None,
            history: None,
            anthropic: AnthropicHeaders::default(),
            gemini_v1: false,
            gemini_array: false,
        }
    }

    /// The model name that the client knows.
    pub(crate) fn shown_model(&self) -> &str {
        self.shown_model.as_deref().unwrap_or(&self.request.model)
    }
}

/// The place of a Responses turn in the history that this gateway keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HistoryTurn {
    /// The id for a response that comes without one.
    pub(crate) id: String,
    /// Who may continue the turn. Empty for a WebSocket turn, whose connection keeps the history.
    pub(crate) scope: String,
    /// What the client asked for. An upstream may be told something else.
    pub(crate) store: bool,
    pub(crate) previous_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct AnthropicHeaders {
    /// `anthropic-version`, unless it is empty.
    pub(crate) version: Option<String>,
    /// The tokens of `anthropic-beta` in the order of the client, each one once.
    pub(crate) beta: Vec<String>,
}
