//! Gemini `GenerateContentRequest` encoding (GEM-3, GEM-4, PG4).

use super::generation::generation_config;
use super::media::validate_media_nodes;
use super::parts::{content_extra, encode_node_part, encode_tool_result};
use super::signatures::{resolve_bound_signatures, sign_imported_calls};
use super::tools::{encode_tool_config, encode_tools, validate_tools};
use crate::urp::decode::gemini::{CONTINUATION_ID_PREFIX, node_extra};
use crate::urp::encode::{EncodeContext, define_protocol_request_encoders, merge_extra};
use crate::urp::media::MediaError;
use crate::urp::{
    GEMINI_BODY_MODEL_KEY, GEMINI_CONTENT_EXTRA_KEY, GEMINI_OMITTED_ROLE_EXTRA_KEY,
    GEMINI_SYSTEM_EXTRA_KEY, ImageSource, Node, OrdinaryRole, ProviderProtocol, StopControl,
    UrpRequest, is_internal_key,
};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

define_protocol_request_encoders!(ProviderProtocol::Gemini, encode_request_consuming);

fn encode_request_consuming(
    req: &mut UrpRequest,
    upstream_model: &str,
    ctx: &EncodeContext<'_>,
) -> Result<Value, MediaError> {
    if !ctx.same_family {
        let mut seen_turn = false;
        for node in &req.input {
            match node.role() {
                Some(OrdinaryRole::System | OrdinaryRole::Developer) => {
                    if seen_turn {
                        return Err(MediaError::capability(
                            "System instructions cannot appear after earlier turns in Gemini.",
                        ));
                    }
                }
                _ if !matches!(node, Node::NextDownstreamEnvelopeExtra { .. }) => seen_turn = true,
                _ => {}
            }
        }
    }
    if req
        .logprobs
        .as_ref()
        .is_some_and(|config| config.enabled && config.top_k.is_some_and(|count| count > 20))
    {
        return Err("Gemini logprobs must be in the range 0 through 20.".into());
    }
    if matches!(&req.stop, Some(StopControl::Multiple(stops)) if stops.len() > 5) {
        return Err("Gemini accepts at most 5 stop sequences.".into());
    }
    validate_tools(req, ctx.tool_rules)?;
    crate::urp::media::prepare_request_in_place(req, ProviderProtocol::Gemini)?;
    if req.input.iter().any(|n| matches!(n, Node::Image {metadata,..} if metadata.image_mask && !metadata.white_edit_mask))
        && let Some(Node::Image {metadata,..}) = req.input.iter_mut().find(|n| matches!(n,Node::Image {role:OrdinaryRole::User,metadata,..} if !metadata.image_mask)) {
        metadata.base_image = true;
    }
    validate_media_nodes(&req.input)?;
    if req.input.iter().any(|node| {
        matches!(node, Node::Image { role, .. } | Node::Audio { role, .. } | Node::File { role, .. } | Node::ProviderItem { role, .. }
            if matches!(role, OrdinaryRole::System | OrdinaryRole::Developer))
    }) {
        return Err(MediaError::capability("Gemini system instructions support text only; media cannot be discarded"));
    }
    let (cut_len, continuation) = {
        let (kept, token) = split_continuation(&req.input);
        (kept.len(), token.cloned())
    };
    let (contents, system) = encode_contents(&mut req.input[..cut_len], ctx)?;
    encode_prepared_request_with_contents(req, upstream_model, ctx, contents, system, continuation)
}

fn encode_prepared_request_with_contents(
    req: &UrpRequest,
    upstream_model: &str,
    ctx: &EncodeContext<'_>,
    contents: Vec<Value>,
    system: Option<Value>,
    continuation: Option<Value>,
) -> Result<Value, MediaError> {
    let continuation = continuation.as_ref();

    let mut obj = Map::new();
    // A resume request must not invent an empty history when the caller omitted it.
    if !contents.is_empty() || !ctx.same_family || !req.extra_body.contains_key("continuationToken")
    {
        obj.insert("contents".into(), Value::Array(contents));
    }
    if let Some(system) = system {
        obj.insert("systemInstruction".into(), system);
    }
    let generation = generation_config(req, ctx);
    if !generation.is_empty() {
        obj.insert("generationConfig".into(), Value::Object(generation));
    }
    if let Some(tools) = req
        .tools
        .as_deref()
        .map(|tools| encode_tools(tools, ctx))
        .filter(|tools| !tools.is_empty())
    {
        obj.insert("tools".into(), Value::Array(tools));
    }
    let tool_config = encode_tool_config(req);
    if !tool_config.is_empty() {
        obj.insert("toolConfig".into(), Value::Object(tool_config));
    }
    if let Some(tier) = req
        .extra_body
        .get("service_tier")
        .and_then(Value::as_str)
        .and_then(gemini_service_tier)
    {
        obj.insert("serviceTier".into(), json!(tier));
    }
    if let Some(token) = continuation {
        obj.insert("continuationToken".into(), token.clone());
    }
    if let Some(identifier) = req
        .extra_body
        .get("safety_identifier")
        .and_then(Value::as_str)
        .filter(|identifier| valid_label_value(identifier))
    {
        let mut labels = req
            .extra_body
            .get("labels")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        labels
            .entry("safety_identifier")
            .or_insert_with(|| json!(identifier));
        obj.insert("labels".into(), Value::Object(labels));
    }
    for (key, value) in &req.extra_body {
        if !is_internal_key(key)
            && !obj.contains_key(key)
            && !matches!(
                key.as_str(),
                "generationConfig"
                    | "tools"
                    | "toolConfig"
                    | "contents"
                    | "systemInstruction"
                    | "service_tier"
                    | "safety_identifier"
            )
        {
            obj.insert(key.clone(), value.clone());
        }
    }
    if !upstream_model.is_empty() {
        obj.remove("model");
        if ctx.same_family
            && let Some(Value::Bool(prefixed)) = req.extra_body.get(GEMINI_BODY_MODEL_KEY)
        {
            let model = upstream_model.trim();
            let model = model.strip_prefix("models/").unwrap_or(model);
            let name = if *prefixed {
                format!("models/{model}")
            } else {
                model.to_owned()
            };
            obj.insert("model".into(), Value::String(name));
        }
    }
    Ok(Value::Object(obj))
}

/// One Content under construction.
struct PendingContent {
    role: OrdinaryRole,
    omit_role: bool,
    parts: Vec<Value>,
    extra: HashMap<String, Value>,
}

/// Groups request nodes into Contents and the system instruction (GEM-3, PG4d, PG4e).
/// System and developer nodes join `systemInstruction`. A Content starts at a node that
/// carries native Content members, at a role change, and at a node with different native
/// Content members. Envelope controls neither split Content nor add Content members.
fn encode_contents(
    nodes: &mut [Node],
    ctx: &EncodeContext<'_>,
) -> Result<(Vec<Value>, Option<Value>), MediaError> {
    let mut call_names: HashMap<String, String> = HashMap::new();
    for node in nodes.iter() {
        if let Node::ToolCall { call_id, name, .. } = node {
            call_names
                .entry(call_id.clone())
                .or_insert_with(|| name.clone());
        }
    }
    let call_name_refs: HashMap<&str, &str> = call_names
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let mut contents = Vec::new();
    let mut pending: Option<PendingContent> = None;
    let mut system_parts = Vec::new();
    let mut system_extra = HashMap::new();
    for node in nodes.iter_mut() {
        let encoded = match &*node {
            Node::ToolResult { .. } => {
                encode_tool_result(node, &call_name_refs)?.map(|part| (OrdinaryRole::User, part))
            }
            _ => encode_node_part(node, true)?,
        };
        let Some((role, mut part)) = encoded else {
            continue;
        };
        if ctx.capabilities.supports_media_resolution {
            add_media_resolution(node, &mut part);
        }
        let extra = content_extra(node);
        if node_extra(node).contains_key(GEMINI_CONTENT_EXTRA_KEY) {
            flush_content(&mut pending, &mut contents);
        }
        if matches!(role, OrdinaryRole::System | OrdinaryRole::Developer) {
            flush_content(&mut pending, &mut contents);
            if let Some(native) = node_extra(node)
                .get(GEMINI_SYSTEM_EXTRA_KEY)
                .and_then(Value::as_object)
            {
                system_extra.extend(
                    native
                        .iter()
                        .map(|(key, value)| (key.clone(), value.clone())),
                );
            }
            system_extra.extend(extra);
            system_parts.push(part);
            continue;
        }
        if pending.as_ref().is_some_and(|content| {
            content.role != role || (!extra.is_empty() && content.extra != extra)
        }) {
            flush_content(&mut pending, &mut contents);
        }
        pending
            .get_or_insert_with(|| PendingContent {
                role,
                omit_role: ctx.same_family
                    && role == OrdinaryRole::User
                    && node_extra(node).contains_key(GEMINI_OMITTED_ROLE_EXTRA_KEY),
                parts: Vec::new(),
                extra,
            })
            .parts
            .push(part);
    }
    flush_content(&mut pending, &mut contents);
    if !ctx.same_family && ctx.capabilities.requires_call_signatures {
        sign_imported_calls(&mut contents);
    }
    let system = (!system_parts.is_empty()).then(|| {
        let mut system = Map::new();
        system.insert("parts".into(), Value::Array(system_parts));
        merge_extra(&mut system, &system_extra);
        Value::Object(system)
    });
    Ok((contents, system))
}

fn flush_content(pending: &mut Option<PendingContent>, contents: &mut Vec<Value>) {
    let Some(mut content) = pending.take() else {
        return;
    };
    if content.parts.is_empty() {
        return;
    }
    resolve_bound_signatures(&mut content.parts, true);
    let mut obj = Map::new();
    if !content.omit_role {
        let role = if content.role == OrdinaryRole::Assistant {
            "model"
        } else {
            "user"
        };
        obj.insert("role".into(), json!(role));
    }
    obj.insert("parts".into(), Value::Array(content.parts));
    merge_extra(&mut obj, &content.extra);
    contents.push(Value::Object(obj));
}

/// PG5d2: resuming a length stop requires the original contents unchanged plus the
/// token. When the trailing assistant turn (after the last user or tool-result node) carries a
/// continuation carrier, that turn is the partial output being resumed: it is cut and its
/// token returned. A continuation carrier anywhere else is stale and encodes as nothing.
fn split_continuation(nodes: &[Node]) -> (&[Node], Option<&Value>) {
    let turn_start = nodes
        .iter()
        .rposition(|node| {
            matches!(node, Node::ToolResult { .. })
                || node
                    .role()
                    .is_some_and(|role| role != OrdinaryRole::Assistant)
        })
        .map_or(0, |index| index + 1);
    // Appended hops carry one token each; only the latest resumes.
    let token = nodes[turn_start..]
        .iter()
        .rev()
        .find_map(|node| match node {
            Node::Reasoning {
                id,
                metadata,
                encrypted: Some(token),
                ..
            } if id
                .as_deref()
                .or(metadata.item_id.as_deref())
                .is_some_and(|id| id.starts_with(CONTINUATION_ID_PREFIX)) =>
            {
                Some(token)
            }
            _ => None,
        });
    match token {
        Some(token) => (&nodes[..turn_start], Some(token)),
        None => (nodes, None),
    }
}

/// Maps a typed image `detail` to Gemini's per-Part media resolution.
fn add_media_resolution(node: &Node, part: &mut Value) {
    let Node::Image {
        source, metadata, ..
    } = node
    else {
        return;
    };
    let detail = metadata.detail.as_deref().or(match source {
        ImageSource::Url { detail, .. } => detail.as_deref(),
        _ => None,
    });
    let level = match detail {
        Some("low") => "MEDIA_RESOLUTION_LOW",
        Some("high") => "MEDIA_RESOLUTION_HIGH",
        Some("original") => "MEDIA_RESOLUTION_ULTRA_HIGH",
        _ => return,
    };
    if let Some(part) = part.as_object_mut() {
        part.entry("mediaResolution")
            .or_insert_with(|| json!({ "level": level }));
    }
}

/// Cloud label value rule from the GenerateContent `labels` reference.
fn valid_label_value(value: &str) -> bool {
    !value.is_empty()
        && value.chars().count() <= 63
        && value
            .chars()
            .all(|c| c.is_lowercase() || c.is_numeric() || c == '_' || c == '-')
}

fn gemini_service_tier(tier: &str) -> Option<&'static str> {
    match tier {
        "default" | "standard" | "standard_only" => Some("standard"),
        "flex" => Some("flex"),
        "priority" => Some("priority"),
        _ => None,
    }
}
