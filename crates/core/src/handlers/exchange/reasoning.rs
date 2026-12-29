//! Recover a portable session only from a vendor's explicit, pre-generation refusal.

use super::*;
use crate::urp::{Kind, Protocol, Sealed};

impl Call {
    pub(super) fn may_retry_reasoning(&self, attempt: &MonoizeAttempt, request: &Request) -> bool {
        if !self.auth.portable_reasoning || self.retried_reasoning {
            return false;
        }
        let Some(protocol @ (Protocol::Responses | Protocol::Gemini | Protocol::Messages)) =
            attempt.provider_type.wire()
        else {
            return false;
        };
        let sent = |state: &Sealed| state.origin == protocol;
        request.input.iter().any(|node| match &node.kind {
            Kind::Reasoning(thought) => match &thought.sealed {
                Some(state) => sent(state),
                None => protocol == Protocol::Messages && node.layout(protocol).is_some(),
            },
            Kind::Compaction(_) => false,
            Kind::ToolResult(result) => result
                .output
                .iter()
                .chain([node])
                .any(|part| part.signature.as_ref().is_some_and(sent)),
            _ => node.signature.as_ref().is_some_and(sent),
        })
    }
}

pub(super) fn refused(error: &UpstreamCallError, provider: ProviderType) -> bool {
    if error.status != Some(StatusCode::BAD_REQUEST)
        || error.source != upstream::UpstreamErrorSource::StructuredBody
    {
        return false;
    }
    let Some(body) = &error.body else {
        return false;
    };
    if body.get("usage").is_some()
        || body.get("usageMetadata").is_some()
        || body.pointer("/response/usage").is_some()
        || body.pointer("/error/usage").is_some()
    {
        return false;
    }
    let detail = &body["error"];
    if provider == ProviderType::Gemini {
        return detail["status"] == "INVALID_ARGUMENT"
            && detail["code"] == 400
            && (error.message == "Corrupted thought signature."
                || detail["details"].as_array().is_some_and(|details| {
                    details
                        .iter()
                        .any(|info| info["reason"] == "INVALID_THOUGHT_SIGNATURE")
                }));
    }
    if detail["type"] != "invalid_request_error" {
        return false;
    }
    match provider {
        ProviderType::Responses => detail["code"] == "invalid_encrypted_content",
        ProviderType::Messages => invalid_signature(&error.message),
        _ => false,
    }
}

fn invalid_signature(message: &str) -> bool {
    let Some((path, reason)) = message.split_once(": ") else {
        return false;
    };
    let Some((message, block)) = path
        .strip_prefix("messages.")
        .and_then(|p| p.split_once(".content."))
    else {
        return false;
    };
    let index = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    if !index(message) {
        return false;
    }
    if let Some(block) = block.strip_suffix(".thinking.signature") {
        return index(block) && reason == "Field required";
    }
    index(block)
        && (reason == "Invalid `signature` in `thinking` block"
            || reason == "`thinking` or `redacted_thinking` blocks in the latest assistant message cannot be modified. These blocks must remain as they were in the original response."
            || reason.starts_with("Invalid `signature` in `thinking` block. The block is bound to a different conversation."))
}
