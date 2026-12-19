use super::snapshot::{Digest, Sink};
use super::*;

/// Canonicalizes a Responses `function_call` / `custom_tool_call` JSON item so
/// Turn 1's upstream output and Turn 2's post-transform pre-strip `Node::ToolCall`
/// produce the exact same digest. Returns `None` if the item is not a valid
/// completed call.
pub(super) fn canonical_call_value(item: &Value) -> Option<Value> {
    let obj = item.as_object()?;
    let kind = obj.get("type").and_then(Value::as_str)?;
    let prefix = match kind {
        "function_call" => "fc_",
        "custom_tool_call" => "ctc_",
        _ => return None,
    };
    if !obj
        .get("call_id")
        .and_then(Value::as_str)
        .is_some_and(|id| !id.is_empty())
        || obj.get("status").is_some_and(|s| s != "completed")
    {
        return None;
    }
    let mut canonical = serde_json::Map::new();
    for (key, value) in obj {
        if key == "status" || crate::urp::is_internal_key(key) {
            continue;
        }
        if key == "id" && !value.as_str().is_some_and(|id| id.starts_with(prefix)) {
            continue;
        }
        canonical.insert(key.clone(), value.clone());
    }
    Some(Value::Object(canonical))
}

fn canonical_call_from_node(node: &crate::urp::Node) -> Option<Value> {
    let crate::urp::Node::ToolCall {
        namespace,
        id,
        tool_type,
        call_id,
        name,
        arguments,
        extra_body,
        ..
    } = node
    else {
        return None;
    };
    if call_id.is_empty() || extra_body.get("status").is_some_and(|s| s != "completed") {
        return None;
    }
    let (item_type, prefix, args_key, args_val) = match tool_type {
        crate::urp::ToolCallType::Function => (
            "function_call",
            "fc_",
            "arguments",
            crate::urp::tool_call_arguments_for_wire(arguments),
        ),
        crate::urp::ToolCallType::Custom => {
            ("custom_tool_call", "ctc_", "input", arguments.clone())
        }
    };
    let mut obj = serde_json::Map::new();
    obj.insert("type".to_string(), Value::String(item_type.to_string()));
    if let Some(id) = id
        && id.starts_with(prefix)
    {
        obj.insert("id".to_string(), Value::String(id.clone()));
    }
    obj.insert("call_id".to_string(), Value::String(call_id.clone()));
    obj.insert("name".to_string(), Value::String(name.clone()));
    if let Some(namespace) = namespace {
        obj.insert("namespace".to_string(), Value::String(namespace.clone()));
    }
    obj.insert(args_key.to_string(), Value::String(args_val));
    for (key, value) in extra_body {
        if key == "status" || crate::urp::is_internal_key(key) {
            continue;
        }
        obj.entry(key.clone()).or_insert_with(|| value.clone());
    }
    if !obj
        .get("id")
        .and_then(Value::as_str)
        .is_some_and(|id| id.starts_with(prefix))
    {
        obj.remove("id");
    }
    Some(Value::Object(obj))
}

// The stateless provider encoder drops unanswered calls. Only an explicit
// reference to the actual, unmodified terminal can prove what it omitted.
// Include positions, ids, names, arguments and all extension fields.
pub(crate) fn output_calls(items: &[Value]) -> Option<Digest> {
    let mut calls = items
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            matches!(
                item.get("type").and_then(Value::as_str),
                Some("function_call" | "custom_tool_call")
            )
        })
        .peekable();
    calls.peek()?;
    let mut sink = Sink::new();
    for (index, call) in calls {
        let canonical = canonical_call_value(call)?;
        write!(sink, "[{index},").ok()?;
        crate::payload::write_json_sorted(&mut sink, &canonical, None).ok()?;
        sink.write_all(b"]").ok()?;
    }
    Some(sink.finish())
}

fn is_instruction_node(node: &crate::urp::Node) -> bool {
    let extra_body = match node {
        crate::urp::Node::Text { extra_body, .. }
        | crate::urp::Node::Image { extra_body, .. }
        | crate::urp::Node::Audio { extra_body, .. }
        | crate::urp::Node::File { extra_body, .. }
        | crate::urp::Node::Refusal { extra_body, .. }
        | crate::urp::Node::Reasoning { extra_body, .. }
        | crate::urp::Node::ToolCall { extra_body, .. }
        | crate::urp::Node::ProviderItem { extra_body, .. }
        | crate::urp::Node::ToolResult { extra_body, .. }
        | crate::urp::Node::NextDownstreamEnvelopeExtra { extra_body } => extra_body,
    };
    extra_body
        .get(crate::urp::RESPONSES_INSTRUCTION_NODE_EXTRA_KEY)
        .and_then(Value::as_bool)
        == Some(true)
}

fn is_promotable_instruction_message(
    role: crate::urp::OrdinaryRole,
    nodes: &[crate::urp::Node],
    extra: &HashMap<String, Value>,
) -> bool {
    matches!(
        role,
        crate::urp::OrdinaryRole::System | crate::urp::OrdinaryRole::Developer
    ) && extra.is_empty()
        && nodes.iter().all(|node| {
            matches!(
                node,
                crate::urp::Node::Text { phase: None, extra_body, .. }
                    if extra_body.keys().all(|key| key == "phase")
            )
        })
        && nodes.iter().any(|node| match node {
            crate::urp::Node::Text { content, .. } => !content.is_empty(),
            _ => false,
        })
}

fn scan_message_orphans(
    nodes: &[crate::urp::Node],
    answered: &HashSet<&str>,
    surviving: &mut usize,
    sink: &mut Sink,
    count: &mut usize,
    active_payload: Option<&crate::payload::Payload>,
) -> Option<()> {
    let mut open_phase: Option<Option<&str>> = None;
    for node in nodes {
        match node {
            crate::urp::Node::ToolCall { call_id, .. } if !answered.contains(call_id.as_str()) => {
                if open_phase.take().is_some() {
                    *surviving += 1;
                }
                let canonical = canonical_call_from_node(node)?;
                serde_json::to_writer(&mut *sink, surviving).ok()?;
                crate::payload::write_json_sorted(&mut *sink, &canonical, active_payload).ok()?;
                *count += 1;
            }
            crate::urp::Node::Image { extra_body, .. }
                if extra_body
                    .contains_key(crate::urp::RESPONSES_IMAGE_GENERATION_CALL_EXTRA_KEY) =>
            {
                if open_phase.take().is_some() {
                    *surviving += 1;
                }
                *surviving += 1;
            }
            crate::urp::Node::Reasoning { .. } | crate::urp::Node::ToolCall { .. } => {
                if open_phase.take().is_some() {
                    *surviving += 1;
                }
                *surviving += 1;
            }
            crate::urp::Node::ProviderItem { extra_body, .. }
                if !extra_body.contains_key(crate::urp::RESPONSES_CONTENT_PART_SHAPE_KEY) =>
            {
                if open_phase.take().is_some() {
                    *surviving += 1;
                }
                *surviving += 1;
            }
            _ => {
                let phase = match node {
                    crate::urp::Node::Text { phase, .. } => phase.as_deref(),
                    _ => None,
                };
                if let Some(prev) = open_phase
                    && prev != phase
                {
                    *surviving += 1;
                }
                open_phase = Some(phase);
            }
        }
    }
    if open_phase.is_some() {
        *surviving += 1;
    }
    Some(())
}

/// Computes the canonical digest + surviving-prefix positions of every orphaned
/// `Node::ToolCall` in a post-transform, pre-orphan-strip `UrpRequest`.
/// Matches `Tip::without_calls` iff no transform deleted, mutated, or shifted
/// any unanswered call from the parent terminal.
pub(crate) fn pre_strip_orphaned_calls(req: &crate::urp::UrpRequest) -> Option<Digest> {
    if ["previous_response_id", "conversation"]
        .into_iter()
        .any(|key| req.extra_body.get(key).is_some_and(|v| !v.is_null()))
    {
        return None;
    }
    let mut answered = HashSet::new();
    let mut any_call = false;
    for node in &req.input {
        match node {
            crate::urp::Node::ToolResult { call_id, .. } => {
                answered.insert(call_id.as_str());
            }
            crate::urp::Node::ToolCall { .. } => any_call = true,
            _ => {}
        }
    }
    if !any_call
        || !req.input.iter().any(|node| match node {
            crate::urp::Node::ToolCall { call_id, .. } => !answered.contains(call_id.as_str()),
            _ => false,
        })
    {
        return None;
    }
    let payload = crate::payload::current();
    let active_payload = payload.as_deref().filter(|p| !p.is_empty());
    let skip_instruction_nodes = req.instructions_format.is_some();
    let mut has_instructions = req.instructions_format.is_some();
    let mut surviving = 0usize;
    let mut sink = Sink::new();
    let mut count = 0usize;

    for run in req
        .input
        .split(|node| skip_instruction_nodes && is_instruction_node(node))
    {
        for envelope in crate::urp::grouping::envelopes(run) {
            match envelope {
                crate::urp::grouping::Envelope::ToolResult { .. } => {
                    surviving += 1;
                }
                crate::urp::grouping::Envelope::Message {
                    role, nodes, extra, ..
                } => {
                    if !has_instructions && is_promotable_instruction_message(role, nodes, &extra) {
                        has_instructions = true;
                        continue;
                    }
                    scan_message_orphans(
                        nodes,
                        &answered,
                        &mut surviving,
                        &mut sink,
                        &mut count,
                        active_payload,
                    )?;
                }
            }
        }
    }
    (count > 0).then(|| sink.finish())
}
