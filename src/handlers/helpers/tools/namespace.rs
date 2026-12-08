use super::*;

pub(in crate::handlers) fn tool_namespace_aliases(
    req: &urp::UrpRequest,
) -> HashMap<String, urp::ToolIdentity> {
    active_tool_transports(req)
        .filter(|(_, transport)| transport.original.namespace.is_some())
        .map(|(name, transport)| (name.to_owned(), transport.original.clone()))
        .collect()
}

pub(super) fn bridge_namespace_selector(
    selector: &mut urp::ToolSelector,
    aliases: &HashMap<String, urp::ToolIdentity>,
) {
    let (name, namespace) = match selector {
        urp::ToolSelector::Function {
            name, namespace, ..
        }
        | urp::ToolSelector::Custom {
            name, namespace, ..
        } => (name, namespace),
        _ => return,
    };
    if namespace.is_some()
        && let Some((alias, _)) = aliases
            .iter()
            .find(|(_, identity)| identity.namespace == *namespace && identity.name == *name)
    {
        name.clone_from(alias);
        *namespace = None;
        selector.nest();
    }
}

fn restore_tool_namespace(
    name: &mut String,
    target_namespace: &mut Option<String>,
    aliases: &HashMap<String, urp::ToolIdentity>,
) {
    if let Some(identity) = aliases.get(name) {
        *name = identity.name.clone();
        *target_namespace = identity.namespace.clone();
    }
}

pub(in crate::handlers) fn restore_tool_namespace_node(
    node: &mut urp::Node,
    aliases: &HashMap<String, urp::ToolIdentity>,
) {
    if let urp::Node::ToolCall {
        name, namespace, ..
    } = node
    {
        restore_tool_namespace(name, namespace, aliases);
    }
}

pub(in crate::handlers) fn restore_tool_namespace_event(
    event: &mut urp::UrpStreamEvent,
    aliases: &HashMap<String, urp::ToolIdentity>,
) {
    match event {
        urp::UrpStreamEvent::NodeStart {
            header: urp::NodeHeader::ToolCall {
                name, namespace, ..
            },
            ..
        } => {
            restore_tool_namespace(name, namespace, aliases);
        }
        urp::UrpStreamEvent::NodeDone { node, .. } => restore_tool_namespace_node(node, aliases),
        urp::UrpStreamEvent::ResponseDone { output, .. } => {
            for entry in output {
                restore_tool_namespace_node(&mut entry.node, aliases);
            }
        }
        _ => {}
    }
}

pub(in crate::handlers) fn restore_messages_custom_tool_calls(
    request: &urp::UrpRequest,
    response: &mut urp::UrpResponse,
) {
    let names = messages_custom_bridge_names(request);
    if names.is_empty() {
        return;
    }
    for node in &mut response.output {
        let urp::Node::ToolCall {
            tool_type,
            name,
            arguments,
            ..
        } = node
        else {
            continue;
        };
        if *tool_type != urp::ToolCallType::Function || !names.contains(name) {
            continue;
        }
        let Ok(Value::Object(object)) = crate::urp::tool_call_json::parse_tool_call_json(arguments)
        else {
            continue;
        };
        let Some(input) = object.get("input").and_then(Value::as_str) else {
            continue;
        };
        *tool_type = urp::ToolCallType::Custom;
        *arguments = input.to_string();
    }
}
