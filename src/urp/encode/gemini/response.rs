//! Gemini `GenerateContentResponse` encoding (GEM-5, GEM-6, GEM-7, PG5).

use super::media::validate_media_nodes;
use super::object_member;
use super::parts::{content_extra, encode_node_part};
use super::signatures::resolve_bound_signatures;
use super::usage::encode_usage_metadata;
use crate::error::StreamErrorDetails;
use crate::urp::decode::gemini::{CONTINUATION_TOKEN_KEY, native_finish_reason};
use crate::urp::encode::merge_extra;
use crate::urp::media::{error_body, prepare_nodes};
use crate::urp::{
    FinishReason, GEMINI_CANDIDATE_EXTRA_KEY, Node, OrdinaryRole, ProviderProtocol,
    ResponseOutcome, ResponseStatus, UrpResponse, citations, logprobs,
};
use axum::http::StatusCode;
use serde_json::{Map, Value, json};
use std::collections::HashMap;

/// DG2a rule 1 `R`: failed finish reasons that encode as a candidate, not as an error.
const NATIVE_FAILURE_FINISH_REASONS: &[&str] = &[
    "OTHER",
    "MALFORMED_FUNCTION_CALL",
    "UNEXPECTED_TOOL_CALL",
    "TOO_MANY_TOOL_CALLS",
    "MISSING_THOUGHT_SIGNATURE",
    "MALFORMED_RESPONSE",
    "IMAGE_OTHER",
    "NO_IMAGE",
];

/// A known native failure or a provider-supplied candidate stop from a newer enum.
pub(crate) fn native_failure_finish(outcome: &ResponseOutcome) -> Option<(&str, Option<&str>)> {
    let error = outcome.error.as_ref()?;
    let code = error.code.as_deref()?;
    (outcome.status == ResponseStatus::Failed
        && (NATIVE_FAILURE_FINISH_REASONS.contains(&code)
            || error.extra_body.get(GEMINI_CANDIDATE_EXTRA_KEY) == Some(&Value::Bool(true))))
    .then_some((code, error.message.as_deref()))
}

pub fn encode_response(resp: &UrpResponse, logical_model: &str) -> Value {
    encode_response_checked(resp, logical_model).unwrap_or_else(|message| error_body(&message))
}

pub fn encode_response_checked(resp: &UrpResponse, logical_model: &str) -> Result<Value, String> {
    if let Some((status, message)) = response_failure(resp) {
        return Ok(super::error_json(status, message));
    }
    let output = prepare_response_nodes(&resp.output)?;
    encode_prepared_response(resp, output, logical_model)
}

/// DG2a rule 2: the HTTP error of a failed or cancelled outcome without a native finish.
pub(crate) fn response_failure(resp: &UrpResponse) -> Option<(StatusCode, &str)> {
    let outcome = resp.outcome.as_ref().filter(|outcome| {
        matches!(
            outcome.status,
            ResponseStatus::Failed | ResponseStatus::Cancelled
        )
    })?;
    if native_failure_finish(outcome).is_some() {
        return None;
    }
    let cancelled = outcome.status == ResponseStatus::Cancelled;
    let error = outcome.error.as_ref();
    let details = error
        .map(|error| StreamErrorDetails::from_urp(error.code.as_deref(), &error.extra_body))
        .unwrap_or_default();
    let status = super::error_status(details, cancelled);
    let message = error
        .and_then(|error| error.message.as_deref())
        .unwrap_or(if cancelled {
            "Upstream response was cancelled"
        } else {
            "Upstream response failed"
        });
    Some((status, message))
}

/// The Parts of one streamed node. A single node has no adjacent Part to bind, so its signature
/// carriers stay standalone.
pub(crate) fn encode_response_node_parts(node: &Node) -> Result<Vec<Value>, String> {
    let mut prepared = prepare_response_nodes(std::slice::from_ref(node))?;
    let mut parts: Vec<Value> = prepared
        .iter_mut()
        .filter_map(|node| encode_node_part(node, true).transpose())
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .map(|(_, part)| part)
        .filter(|part| !part.is_null())
        .collect();
    resolve_bound_signatures(&mut parts, false);
    Ok(parts)
}

/// Media-prepared response nodes. Every node Gemini cannot carry, and every non-assistant
/// node, fails the response. A foreign provider item has no Part, so its role does not matter.
fn prepare_response_nodes(nodes: &[Node]) -> Result<Vec<Node>, String> {
    let prepared = prepare_nodes(nodes, crate::urp::media::MediaTarget::GeminiResponse)?;
    validate_media_nodes(&prepared)?;
    if prepared.iter().any(|node| match node {
        Node::ProviderItem {
            origin_protocol,
            role,
            ..
        } => *origin_protocol == ProviderProtocol::Gemini && *role != OrdinaryRole::Assistant,
        node => node
            .role()
            .is_some_and(|role| role != OrdinaryRole::Assistant),
    }) {
        return Err("Gemini response content must have the assistant role".into());
    }
    Ok(prepared)
}

fn encode_prepared_response(
    resp: &UrpResponse,
    output: Vec<Node>,
    logical_model: &str,
) -> Result<Value, String> {
    let mut parts = Vec::new();
    let mut emitted = Vec::new();
    let mut content_members = HashMap::new();
    for mut node in output {
        for (key, value) in content_extra(&node) {
            content_members.entry(key).or_insert(value);
        }
        if let Some((OrdinaryRole::Assistant, part)) = encode_node_part(&mut node, false)?
            && !part.is_null()
        {
            parts.push(part);
            // A refusal is answer text on the wire: it shifts the citation ranges of later text,
            // and token scores must cover it.
            emitted.push(match node {
                Node::Refusal {
                    id,
                    content,
                    logprobs,
                    extra_body,
                } => Node::Text {
                    id,
                    role: OrdinaryRole::Assistant,
                    content,
                    logprobs,
                    citations: Vec::new(),
                    signature: None,
                    phase: None,
                    cache_breakpoint: None,
                    extra_body,
                },
                node => node,
            });
        }
    }
    for removed in resolve_bound_signatures(&mut parts, false) {
        emitted.remove(removed);
    }

    let metadata = resp
        .extra_body
        .get(GEMINI_CANDIDATE_EXTRA_KEY)
        .and_then(Value::as_object);
    let mut candidate = Map::new();
    candidate.insert("index".into(), json!(0));
    if !parts.is_empty() || metadata.and_then(|m| m.get("content")) != Some(&Value::Null) {
        let mut content = Map::new();
        content.insert("role".into(), json!("model"));
        content.insert("parts".into(), Value::Array(parts));
        merge_extra(&mut content, &content_members);
        candidate.insert("content".into(), Value::Object(content));
    }
    encode_candidate_finish(&mut candidate, resp, metadata);
    if let Some(metadata) = metadata {
        for (key, value) in metadata {
            if !matches!(
                key.as_str(),
                "content" | "finishReason" | "continuationToken" | "logprobsResult" | "avgLogprobs"
            ) {
                candidate
                    .entry(key.clone())
                    .or_insert_with(|| value.clone());
            }
        }
    }
    encode_candidate_annotations(&mut candidate, &emitted);

    let mut body = Map::new();
    body.insert(
        "candidates".into(),
        Value::Array(vec![Value::Object(candidate)]),
    );
    if let Some(usage) = &resp.usage {
        body.insert("usageMetadata".into(), encode_usage_metadata(usage));
    }
    body.insert("modelVersion".into(), json!(logical_model));
    body.insert("responseId".into(), json!(resp.id));
    merge_extra(&mut body, &resp.extra_body);
    if is_prompt_block_response(resp) {
        if resp
            .extra_body
            .get(GEMINI_CANDIDATE_EXTRA_KEY)
            .is_some_and(Value::is_array)
        {
            body.insert("candidates".into(), json!([]));
        } else {
            body.remove("candidates");
        }
    } else if let Some(feedback) = body
        .get_mut("promptFeedback")
        .and_then(Value::as_object_mut)
    {
        feedback.remove("blockReason");
    }
    Ok(Value::Object(body))
}

fn encode_candidate_finish(
    candidate: &mut Map<String, Value>,
    resp: &UrpResponse,
    metadata: Option<&Map<String, Value>>,
) {
    // DG2a rule 1: the decoder moved a native failure's `finishMessage` into the typed error.
    if let Some((reason, message)) = resp.outcome.as_ref().and_then(native_failure_finish) {
        candidate.insert("finishReason".into(), json!(reason));
        if let Some(message) = message {
            candidate.insert("finishMessage".into(), json!(message));
        }
    } else {
        let finish = response_finish_reason(resp);
        // Never restore a native alias after a transform changed the typed outcome.
        let spelling = metadata
            .filter(|m| {
                native_finish_reason(m) == finish && (finish.is_some() || resp.outcome.is_none())
            })
            .and_then(|m| m.get("finishReason"))
            .and_then(Value::as_str)
            .or_else(|| finish.map(finish_reason_to_gemini));
        if let Some(reason) = spelling {
            candidate.insert("finishReason".into(), json!(reason));
        }
        if finish == Some(FinishReason::Length)
            && let Some(token) = resp
                .outcome
                .as_ref()
                .and_then(|outcome| outcome.incomplete_extra.get(CONTINUATION_TOKEN_KEY))
                .and_then(Value::as_str)
                .filter(|token| !token.is_empty())
        {
            candidate.insert("continuationToken".into(), json!(token));
        }
    }
}

/// Citations, grounding, and token scores derived from the current typed nodes. Retained
/// native copies never restore a deleted citation or score (GEM-6).
fn encode_candidate_annotations(candidate: &mut Map<String, Value>, emitted: &[Node]) {
    let sources = citations::encode_gemini(emitted);
    if !sources.is_empty() {
        let metadata = object_member(candidate, "citationMetadata");
        metadata.insert("citationSources".into(), Value::Array(sources));
    } else if let Some(metadata) = candidate
        .get_mut("citationMetadata")
        .and_then(Value::as_object_mut)
    {
        metadata.remove("citationSources");
    }
    if let Some(metadata) = candidate
        .get_mut("groundingMetadata")
        .and_then(Value::as_object_mut)
    {
        if metadata.contains_key("groundingSupports") {
            metadata.remove("groundingChunks");
        }
        metadata.remove("groundingSupports");
    }
    if let Some(Value::Object(grounding)) = citations::encode_gemini_grounding(emitted) {
        object_member(candidate, "groundingMetadata").extend(grounding);
    }
    if let Some(scores) = logprobs::encode_gemini(emitted) {
        candidate.insert("logprobsResult".into(), scores);
        if let Some(average) = logprobs::gemini_summary(emitted) {
            candidate.insert("avgLogprobs".into(), json!(average));
        }
    }
}

/// A response that only reports a blocked prompt: Gemini sends it without candidates.
pub(crate) fn is_prompt_block_response(resp: &UrpResponse) -> bool {
    if response_finish_reason(resp) != Some(FinishReason::ContentFilter) {
        return false;
    }
    let Some(reason) = resp
        .extra_body
        .get("promptFeedback")
        .and_then(|value| value.get("blockReason"))
        .and_then(Value::as_str)
    else {
        return false;
    };
    matches!(resp.output.as_slice(), [Node::Refusal { content, .. }] if *content == format!("Gemini blocked the prompt: {reason}"))
}

/// GEM-5: a typed outcome decides the native finish reason; queued and in-progress responses
/// have none.
fn response_finish_reason(response: &UrpResponse) -> Option<FinishReason> {
    if let Some(outcome) = &response.outcome {
        match outcome.status {
            ResponseStatus::Queued | ResponseStatus::InProgress => return None,
            ResponseStatus::Incomplete => {
                return Some(match outcome.incomplete_reason.as_deref() {
                    Some("max_output_tokens" | "context_length_exceeded") => FinishReason::Length,
                    Some("content_filter") => FinishReason::ContentFilter,
                    _ => match response.finish_reason {
                        Some(FinishReason::ContentFilter) => FinishReason::ContentFilter,
                        _ => FinishReason::Length,
                    },
                });
            }
            ResponseStatus::Completed => return Some(FinishReason::Stop),
            _ => {}
        }
    }
    response.finish_reason
}

fn finish_reason_to_gemini(finish_reason: FinishReason) -> &'static str {
    match finish_reason {
        FinishReason::Length | FinishReason::ContextLimit => "MAX_TOKENS",
        FinishReason::ToolCalls | FinishReason::Stop => "STOP",
        FinishReason::ContentFilter => "SAFETY",
        _ => "OTHER",
    }
}
