//! How the serving attempt sent its input upstream. Admin request logs show it.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DispatchTransport {
    Http,
    Websocket,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DispatchInput {
    /// The complete input.
    Full,
    /// Only the input after an upstream parent response.
    Delta,
    /// The upstream no longer held the parent, so the complete input followed.
    Replayed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpstreamDispatch {
    pub transport: DispatchTransport,
    pub input: DispatchInput,
    /// Leading input items that the parent response covers.
    #[serde(default)]
    pub reused_items: u32,
}

impl UpstreamDispatch {
    /// A send that continues from a parent covering `reused` input items, or
    /// a complete send when `reused` is `None`.
    pub fn new(transport: DispatchTransport, reused: Option<usize>) -> Self {
        Self {
            transport,
            input: if reused.is_some() {
                DispatchInput::Delta
            } else {
                DispatchInput::Full
            },
            reused_items: reused.map_or(0, |items| u32::try_from(items).unwrap_or(u32::MAX)),
        }
    }

    #[must_use]
    pub fn replayed(self) -> Self {
        Self {
            input: DispatchInput::Replayed,
            ..self
        }
    }
}
