use crate::urp::{
    Node, NodeHeader, ToolDefinition, ToolSelector, UrpRequest, UrpResponse, UrpStreamEvent,
};
use std::collections::BTreeMap;
use std::sync::LazyLock;

static DEFAULT_ALIASES: LazyLock<BTreeMap<String, String>> =
    LazyLock::new(|| BTreeMap::from([("view_image".to_owned(), "client_view_image".to_owned())]));

fn forward_map(map: &BTreeMap<String, String>) -> &BTreeMap<String, String> {
    if map.is_empty() {
        &DEFAULT_ALIASES
    } else {
        map
    }
}

pub(super) fn reverse_map(forward: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    forward_map(forward)
        .iter()
        .map(|(original, alias)| (alias.clone(), original.clone()))
        .collect()
}

fn rename_string(name: &mut String, map: &BTreeMap<String, String>) {
    if let Some(renamed) = map.get(name) {
        name.clone_from(renamed);
    }
}

fn is_renamable_tool_type(tool_type: &str) -> bool {
    matches!(tool_type, "function" | "custom")
}

fn rename_tool_definition(tool: &mut ToolDefinition, map: &BTreeMap<String, String>) {
    if !is_renamable_tool_type(&tool.tool_type) {
        return;
    }
    if let Some(name) = tool.name.as_mut() {
        rename_string(name, map);
    }
    if let Some(function) = tool.function.as_mut() {
        rename_string(&mut function.name, map);
    }
    if let Some(custom) = tool.custom.as_mut() {
        rename_string(&mut custom.name, map);
    }
}

fn rename_node(node: &mut Node, map: &BTreeMap<String, String>) {
    if let Node::ToolCall { name, .. } = node {
        rename_string(name, map);
    }
}

fn rename_header(header: &mut NodeHeader, map: &BTreeMap<String, String>) {
    if let NodeHeader::ToolCall { name, .. } = header {
        rename_string(name, map);
    }
}

pub(super) fn apply_request(req: &mut UrpRequest, map: &BTreeMap<String, String>) {
    let map = forward_map(map);
    if let Some(tools) = req.tools.as_mut() {
        for tool in tools {
            rename_tool_definition(tool, map);
        }
    }
    for node in &mut req.input {
        rename_node(node, map);
    }
    if let Some(choice) = req.tool_choice.as_mut() {
        for selector in choice.selectors_mut() {
            if let ToolSelector::Function { name, .. } | ToolSelector::Custom { name, .. } =
                selector
            {
                rename_string(name, map);
            }
        }
    }
}

pub(super) fn apply_response_reverse(resp: &mut UrpResponse, forward: &BTreeMap<String, String>) {
    let forward = forward_map(forward);
    for node in &mut resp.output {
        if let Node::ToolCall { name, .. } = node
            && let Some(original) = forward
                .iter()
                .find_map(|(orig, alias)| (alias == name).then_some(orig))
        {
            name.clone_from(original);
        }
    }
}

pub(super) fn apply_stream(event: &mut UrpStreamEvent, map: &BTreeMap<String, String>) {
    match event {
        UrpStreamEvent::NodeStart { header, .. } => rename_header(header, map),
        UrpStreamEvent::NodeDone { node, .. } => rename_node(node, map),
        UrpStreamEvent::ResponseDone { output, .. } => {
            for entry in output {
                rename_node(&mut entry.node, map);
            }
        }
        _ => {}
    }
}
