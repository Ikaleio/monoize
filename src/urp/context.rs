use super::{ProviderProtocol, ToolCallType};
use serde::Deserialize;
use std::collections::HashMap;

/// Trusted request state that stays outside serialized URP and provider payloads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RequestContext {
    pub username: Option<String>,
    pub api_key_id: Option<String>,
    pub downstream_model: Option<String>,
    /// An explicit null forbids inferred continuation on this turn only.
    pub reset_response_parent: bool,
    pub response_history: Option<ResponseHistoryContext>,
    pub tool_transports: HashMap<String, ToolTransport>,
    /// True when a Monoize rule inserted top-level `cache_control` in this attempt. Typed markers
    /// carry their own ownership flag, so moving or merging nodes cannot transfer it.
    pub anthropic_request_cache_owned: bool,
    /// Downstream `/v1/messages` headers forwarded only to `type=messages` upstreams (PM8, PM8h).
    pub anthropic_client_headers: AnthropicClientHeaders,
    /// True when the downstream Gemini request arrived on `/v1/models/...` rather than `/v1beta/models/...`.
    pub gemini_v1: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnthropicClientHeaders {
    /// Non-empty downstream `anthropic-version` value.
    pub version: Option<String>,
    /// Downstream `anthropic-beta` tokens in first-seen order without duplicates.
    pub beta: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResponseHistoryContext {
    pub id: String,
    pub scope: String,
    pub store: bool,
    pub previous_response_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolIdentity {
    pub namespace: Option<String>,
    pub name: String,
    pub tool_type: ToolCallType,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolTransport {
    pub protocol: ProviderProtocol,
    pub wire_type: ToolCallType,
    pub original: ToolIdentity,
}

pub(super) fn discard_wire_context<'de, D>(deserializer: D) -> Result<RequestContext, D::Error>
where
    D: serde::Deserializer<'de>,
{
    // Consuming the field prevents serde flatten from treating it as provider extras.
    serde::de::IgnoredAny::deserialize(deserializer)?;
    Ok(RequestContext::default())
}
