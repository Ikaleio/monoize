use super::{custom_tools, tool_aliases};
use crate::glob::case_sensitive_glob_match;
use crate::urp::capabilities::{
    ResolvedModelCapabilities, SystemRoleWire, validate_tool_name_aliases,
};
use crate::urp::{Node, OrdinaryRole, ReasoningEffort, UrpRequest};
use std::collections::HashSet;

pub fn normalize_request_for_capabilities(
    req: &mut UrpRequest,
    caps: &ResolvedModelCapabilities,
) -> Result<(), String> {
    if let Some(aliases) = &caps.tool_name_aliases {
        validate_tool_name_aliases(aliases)?;
    }
    if let Some(lowering) = &caps.custom_tools_lowering {
        lowering.validate()?;
    }
    if let Some(wire) = caps.system_role_wire {
        remap_system_role(&mut req.input, wire);
    }
    if caps.strip_orphaned_tool_calls {
        strip_orphaned_tool_calls(&mut req.input);
    }
    if caps.merge_consecutive_roles {
        req.input.dedup_by(merge_text);
    }
    if let Some(content) = &caps.append_empty_user
        && req.input.last().and_then(Node::role) == Some(OrdinaryRole::Assistant)
    {
        req.input.push(Node::text(OrdinaryRole::User, content));
    }
    if let Some(rules) = &caps.effort_model_suffixes
        && let Some(effort) = req.reasoning.as_ref().and_then(|r| r.effort.as_ref())
        && !matches!(effort, ReasoningEffort::Custom(_))
        && let Some(rule) = rules
            .iter()
            .find(|rule| case_sensitive_glob_match(&rule.pattern, &req.model))
    {
        let mut suffix = rule.suffix.split("{effort}");
        req.model.push_str(suffix.next().unwrap());
        for part in suffix {
            req.model.push_str(effort.as_str());
            req.model.push_str(part);
        }
    }
    if let Some(stream) = caps.force_upstream_stream {
        req.stream = Some(stream);
    }
    if let Some(lowering) = &caps.custom_tools_lowering {
        custom_tools::apply_request(req, lowering)?;
    }
    if let Some(aliases) = &caps.tool_name_aliases {
        tool_aliases::apply_request(req, aliases);
    }
    Ok(())
}

fn remap_system_role(nodes: &mut [Node], wire: SystemRoleWire) {
    let role = match wire {
        SystemRoleWire::System => OrdinaryRole::System,
        SystemRoleWire::Developer => OrdinaryRole::Developer,
    };
    for node in nodes {
        match node {
            Node::Text { role: current, .. }
            | Node::Image { role: current, .. }
            | Node::Audio { role: current, .. }
            | Node::File { role: current, .. }
            | Node::ProviderItem { role: current, .. }
                if matches!(current, OrdinaryRole::System | OrdinaryRole::Developer) =>
            {
                *current = role;
            }
            _ => {}
        }
    }
}

// Vec::dedup_by removes the first argument and keeps the second.
fn merge_text(next: &mut Node, previous: &mut Node) -> bool {
    let (
        Node::Text {
            role: last_role,
            content: last_content,
            phase: last_phase,
            cache_breakpoint: last_breakpoint,
            extra_body: last_extra,
            ..
        },
        Node::Text {
            role,
            content,
            phase,
            cache_breakpoint,
            extra_body,
            ..
        },
    ) = (previous, next)
    else {
        return false;
    };
    // ROLE-9: content after a marker must stay outside the cached prefix.
    if last_role != role || last_phase != phase || last_breakpoint.is_some() {
        return false;
    }
    last_content.push_str(content);
    *last_breakpoint = cache_breakpoint.take();
    for (key, value) in extra_body.drain() {
        last_extra.entry(key).or_insert(value);
    }
    true
}

fn strip_orphaned_tool_calls(input: &mut Vec<Node>) {
    let results: HashSet<_> = input
        .iter()
        .filter_map(|node| match node {
            Node::ToolResult { call_id, .. } => Some(call_id.clone()),
            _ => None,
        })
        .collect();
    input.retain(|node| match node {
        Node::ToolCall { call_id, .. } => results.contains(call_id),
        _ => true,
    });
}
