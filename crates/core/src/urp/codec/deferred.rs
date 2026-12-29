//! The client, not the model provider, runs a search function. Keep it callable even when
//! the provider has its own hosted search: only the client knows which tools it can return.

use super::adapt::refers_to;
use crate::urp::{
    ConfigUpdate, Kind, Losses, Node, Owner, Protocol, Request, Role, Tool, ToolChange, ToolChoice,
    ToolEntry, ToolResult,
};
use std::collections::HashMap;

pub(super) fn is_addition(node: &Node) -> bool {
    let Kind::ConfigUpdate(update) = &node.kind else {
        return false;
    };
    matches!(&update.tools, Some(ToolChange::Edit { add, remove })
        if remove.is_empty() && !add.is_empty() && add.iter().all(|e| matches!(e, ToolEntry::Define(_))))
        && update.reasoning.is_none()
        && update.response_format.is_none()
        && !update.turn_only
}

fn required(tool: &Tool, choice: Option<&ToolChoice>) -> bool {
    match choice {
        Some(ToolChoice::Tool { tool: reference }) => refers_to(reference, tool),
        Some(ToolChoice::Allowed { tools, .. }) => tools.iter().any(|r| refers_to(r, tool)),
        _ => false,
    }
}

fn reference(part: &Node) -> Option<&str> {
    match &part.kind {
        Kind::ConfigUpdate(update) => update.tool_reference(),
        _ => None,
    }
}

/// Load in discovery order, never declaration order. This also keeps the prefix of the
/// function declarations stable on protocols that only have one list for the whole prompt.
pub(super) fn load(request: &mut Request, incremental: bool, losses: &mut Losses) {
    let defer =
        request.tools.iter().any(|tool| tool.deferred == Some(true)) && request.client_discovery();
    let choice = request.tool_choice.as_ref();
    let mut pending = HashMap::new();
    for mut tool in request.tools.extract_if(.., |tool| {
        if tool.deferred != Some(true) || tool.name.is_none() {
            return false;
        }
        tool.deferred = None;
        defer && !required(tool, choice)
    }) {
        if let Some(name) = tool.name.take() {
            pending.insert(name, tool);
        }
    }
    let mut additions = Vec::new();
    for (index, node) in request.input.nodes.iter_mut().enumerate() {
        if !matches!(&node.kind, Kind::ToolResult(r) if r.output.iter().any(|p| reference(p).is_some()))
        {
            continue;
        }
        let Kind::ToolResult(result) = &mut node.kind else {
            unreachable!()
        };
        let loaded = resolve(result, &mut pending, losses);
        if !incremental {
            request.tools.extend(loaded);
        } else if !loaded.is_empty() {
            let add = loaded
                .into_iter()
                .map(|tool| ToolEntry::Define(Box::new(tool)))
                .collect();
            let update = ConfigUpdate {
                tools: Some(ToolChange::Edit {
                    add,
                    remove: Vec::new(),
                }),
                ..ConfigUpdate::default()
            };
            let item = Node::new(Role::Developer, Kind::ConfigUpdate(Box::new(update)));
            additions.push((index + 1, item));
        }
    }
    for (position, item) in additions.into_iter().rev() {
        request.input.nodes.insert(position, item.into());
    }
}

fn resolve(
    result: &mut ToolResult,
    pending: &mut HashMap<String, Tool>,
    losses: &mut Losses,
) -> Vec<Tool> {
    let mut loaded = Vec::new();
    for part in &mut result.output {
        let Some(name) = reference(part) else {
            continue;
        };
        let text = format!("Tool reference: {name}\n");
        if !result.is_error
            && let Some((name, mut tool)) = pending.remove_entry(name)
        {
            tool.name = Some(name);
            loaded.push(tool);
        }
        *part = Node::text(Role::Tool, text);
        losses.add(Owner::Node, Some(Protocol::Messages), "tool_reference");
    }
    loaded
}
