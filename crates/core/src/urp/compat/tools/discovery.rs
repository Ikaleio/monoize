//! Only the client knows its deferred tools. Let it run the search, then make its actual
//! results callable on protocols without a client discovery item.

use super::{Aliases, Lowering, Original, ToolId};
use crate::urp::{
    BuiltinCall, BuiltinTool, ConfigUpdate, Executor, Kind, Node, Protocol, Request, Role, Tool,
    ToolCall, ToolChange, ToolChoice, ToolEntry, ToolRef, ToolResult, ToolSpec, ToolSyntax,
    compat::request::Route,
};

pub(in crate::urp::compat) fn prepare(request: &mut Request, route: &Route<'_>) -> Option<String> {
    if !route.foreign_client
        || !matches!(route.target.protocol, Protocol::Messages | Protocol::Gemini)
        || !route.tool_rules.responses.accepts("tool_search")
    {
        return None;
    }
    let index = request.tools.iter().position(|tool| {
        matches!(
            tool.spec,
            ToolSpec::Builtin {
                tool: BuiltinTool::ToolSearch,
                client_search: Some(_),
                ..
            }
        )
    })?;
    let mut name = String::from("tool_search");
    while request
        .tools
        .iter()
        .any(|tool| tool.name.as_ref() == Some(&name))
    {
        name.insert(0, '_');
    }
    let tool = &mut request.tools[index];
    let ToolSpec::Builtin { client_search, .. } = &mut tool.spec else {
        unreachable!()
    };
    tool.spec = ToolSpec::Function {
        parameters: client_search.take().unwrap().parameters,
        output_schema: None,
        strict: None,
    };
    tool.name = Some(name.clone());
    tool.native = None;
    let replace = |reference: &mut ToolRef| {
        if matches!(
            reference,
            ToolRef::Builtin {
                tool: BuiltinTool::ToolSearch,
                ..
            }
        ) {
            *reference = ToolRef::Client {
                name: name.clone(),
                namespace: None,
                syntax: ToolSyntax::Function,
            };
        }
    };
    match &mut request.tool_choice {
        Some(ToolChoice::Tool { tool }) => replace(tool),
        Some(ToolChoice::Allowed { tools, .. }) => tools.iter_mut().for_each(replace),
        _ => {}
    }
    request.tools.retain_mut(visible);
    for node in &mut request.input.nodes {
        match &node.kind {
            Kind::BuiltinCall(call)
                if call.tool == BuiltinTool::ToolSearch && call.executor == Executor::Client =>
            {
                let Kind::BuiltinCall(call) = &mut node.kind else {
                    unreachable!()
                };
                node.kind = Kind::ToolCall(ToolCall {
                    call_id: call.call_id.take(),
                    name: name.clone(),
                    namespace: None,
                    syntax: ToolSyntax::Function,
                    arguments: call.arguments.take(),
                    caller: call.caller.take(),
                    detached: false,
                });
            }
            Kind::BuiltinResult(result)
                if result.tool == BuiltinTool::ToolSearch
                    && result.executor == Executor::Client =>
            {
                activate(node, &name, &mut request.tools);
            }
            _ => continue,
        }
        node.native = None;
    }
    Some(name)
}

fn visible(tool: &mut Tool) -> bool {
    if tool.deferred == Some(true) {
        return false;
    }
    if let ToolSpec::Namespace { tools } = &mut tool.spec {
        tools.retain_mut(visible);
        return !tools.is_empty();
    }
    true
}

fn activate(node: &mut Node, name: &str, tools: &mut Vec<Tool>) {
    let Kind::BuiltinResult(result) = &mut node.kind else {
        unreachable!()
    };
    let mut add = Vec::new();
    for mut tool in result.tools.drain(..) {
        let Some(label) = tool.name.as_ref() else {
            continue;
        };
        tool.deferred = None;
        if let ToolSpec::Namespace { tools: members } = &mut tool.spec {
            // A later search can expose another member of the same namespace. The normal
            // namespace lowering deduplicates individual members, not entire namespaces.
            for member in members {
                member.deferred = None;
                if let Some(method) = &member.name {
                    add.push(reference(member, method, Some(label.clone())));
                }
            }
        } else {
            add.push(reference(&tool, label, None));
            if tools.iter().any(|known| known.name.as_ref() == Some(label)) {
                continue;
            }
        }
        tools.push(tool);
    }
    node.kind = Kind::ToolResult(ToolResult {
        call_id: result.call_id.take(),
        name: Some(name.to_owned()),
        namespace: None,
        syntax: ToolSyntax::Function,
        is_error: result.is_error,
        status: None,
        caller: result.caller.take(),
        output: vec![Node::new(
            Role::Tool,
            Kind::ConfigUpdate(Box::new(ConfigUpdate {
                tools: Some(ToolChange::Edit {
                    add,
                    remove: Vec::new(),
                }),
                ..Default::default()
            })),
        )],
    });
}

fn reference(tool: &Tool, name: &str, namespace: Option<String>) -> ToolEntry {
    let syntax = match tool.spec {
        ToolSpec::Custom { .. } => ToolSyntax::Custom,
        _ => ToolSyntax::Function,
    };
    ToolEntry::Enable(ToolRef::Client {
        name: name.to_owned(),
        namespace,
        syntax,
    })
}

impl Lowering<'_> {
    /// Only after surveying all declarations do we know the collision-free wire names.
    pub(super) fn describe_search(&mut self, result: &mut ToolResult) {
        let [part] = result.output.as_mut_slice() else {
            return;
        };
        let Kind::ConfigUpdate(update) = &mut part.kind else {
            return;
        };
        let Some(ToolChange::Edit { add, .. }) = update.tools.take() else {
            return;
        };
        let names: Vec<_> = add
            .into_iter()
            .filter_map(|entry| {
                let ToolEntry::Enable(ToolRef::Client {
                    namespace,
                    name,
                    syntax,
                }) = entry
                else {
                    return None;
                };
                Some(self.known_as(&ToolId { namespace, name }, syntax).0.name)
            })
            .collect();
        *part = Node::text(Role::Tool, serde_json::json!({"tools": names}).to_string());
    }
}

impl Aliases {
    pub(in crate::urp::compat) fn client_search(&mut self, name: String) {
        let id = ToolId {
            namespace: None,
            name,
        };
        if let Some(alias) = self.0.values_mut().find(|alias| alias.id == id) {
            alias.is_search = true;
        } else {
            self.0.insert(
                id.clone(),
                Original {
                    id,
                    is_custom: false,
                    is_patch: false,
                    is_search: true,
                },
            );
        }
    }
}

pub(super) fn restore(node: &mut Node) {
    let Kind::ToolCall(call) = &mut node.kind else {
        unreachable!()
    };
    node.kind = Kind::BuiltinCall(BuiltinCall {
        tool: BuiltinTool::ToolSearch,
        executor: Executor::Client,
        call_id: Some(
            call.call_id
                .take()
                .unwrap_or_else(|| format!("call_{}", uuid::Uuid::new_v4().simple())),
        ),
        name: None,
        server: None,
        search: None,
        arguments: call.arguments.take(),
        is_error: false,
        caller: call.caller.take(),
    });
    node.native = None;
}
