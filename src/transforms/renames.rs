//! Tool name rewrites requested by request-phase rules, restored automatically on responses.

use crate::transforms::output::OutputRule;
use crate::urp::{
    Kind, Node, Request, Tool, ToolCall, ToolChange, ToolChoice, ToolEntry, ToolRef, ToolSpec,
};
use std::collections::HashMap;

/// Maps each rewritten upstream tool name back to the client's original name.
#[derive(Debug, Clone, Default)]
pub struct ToolRenames {
    originals: HashMap<String, String>,
}

impl ToolRenames {
    pub fn is_empty(&self) -> bool {
        self.originals.is_empty()
    }

    /// Renames top-level client tool `from` to `to` across declarations, `tool_choice`, history
    /// calls/results, and tool changes, and records the inverse mapping for response restoration.
    pub fn apply(&mut self, request: &mut Request, from: &str, to: &str) -> Result<(), String> {
        if from.is_empty() || to.is_empty() {
            return Err("tool names cannot be empty".to_owned());
        }
        if from == to {
            return Ok(());
        }
        if self.originals.contains_key(to) || has_client_tool(request, to) {
            return Err(format!("a tool named `{to}` already exists"));
        }
        rename_in_request(request, from, to);
        // Composing sequential renames (a -> b, b -> c) maps c directly back to a, and cancels
        // out when renamed back to the original name.
        let original = self
            .originals
            .remove(from)
            .unwrap_or_else(|| from.to_owned());
        if original != to {
            self.originals.insert(to.to_owned(), original);
        }
        Ok(())
    }

    /// Output rule that restores rewritten tool call names in both streaming and complete responses.
    pub fn restore(&self) -> Box<dyn OutputRule> {
        Box::new(Restore(self.originals.clone()))
    }
}

struct Restore(HashMap<String, String>);

impl OutputRule for Restore {
    fn call(&mut self, _index: u32, call: &mut ToolCall) {
        if call.namespace.is_none()
            && let Some(original) = self.0.get(&call.name)
        {
            call.name.clone_from(original);
        }
    }
}

fn is_client_tool(tool: &Tool, name: &str) -> bool {
    matches!(
        tool.spec,
        ToolSpec::Function { .. } | ToolSpec::Custom { .. }
    ) && tool.name.as_deref() == Some(name)
}

fn is_client_ref(reference: &ToolRef, name: &str) -> bool {
    matches!(
        reference,
        ToolRef::Client {
            name: found,
            namespace: None,
            ..
        } if found == name
    )
}

fn has_in_changes(changes: &[ToolChange], name: &str) -> bool {
    changes.iter().any(|change| match change {
        ToolChange::Replace { tools } => has_in_entries(tools, name),
        ToolChange::Edit { add, remove } => {
            has_in_entries(add, name) || remove.iter().any(|r| is_client_ref(r, name))
        }
    })
}

fn has_in_entries(entries: &[ToolEntry], name: &str) -> bool {
    entries.iter().any(|entry| match entry {
        ToolEntry::Define(tool) => is_client_tool(tool, name),
        ToolEntry::Enable(reference) => is_client_ref(reference, name),
    })
}

fn has_client_tool(request: &Request, name: &str) -> bool {
    if request.tools.iter().any(|tool| is_client_tool(tool, name)) {
        return true;
    }
    let in_choice = match &request.tool_choice {
        Some(ToolChoice::Tool { tool }) => is_client_ref(tool, name),
        Some(ToolChoice::Allowed { tools, .. }) => tools.iter().any(|r| is_client_ref(r, name)),
        _ => false,
    };
    if in_choice {
        return true;
    }
    request.input.nodes.iter().any(|node| match &node.kind {
        Kind::ToolCall(call) => call.namespace.is_none() && call.name == name,
        Kind::ToolResult(result) => {
            result.namespace.is_none() && result.name.as_deref() == Some(name)
        }
        Kind::ConfigUpdate(update) => has_in_changes(update.tools.as_slice(), name),
        Kind::Compaction(compaction) => has_in_changes(&compaction.tool_changes, name),
        _ => false,
    })
}

fn rename_tool_def(tool: &mut Tool, from: &str, to: &str) {
    if is_client_tool(tool, from) {
        tool.name = Some(to.to_owned());
    }
}

fn rename_ref(reference: &mut ToolRef, from: &str, to: &str) {
    if let ToolRef::Client {
        name,
        namespace: None,
        ..
    } = reference
        && name == from
    {
        to.clone_into(name);
    }
}

fn rename_entries(entries: &mut [ToolEntry], from: &str, to: &str) {
    for entry in entries {
        match entry {
            ToolEntry::Define(tool) => rename_tool_def(tool, from, to),
            ToolEntry::Enable(reference) => rename_ref(reference, from, to),
        }
    }
}

fn rename_changes(changes: &mut [ToolChange], from: &str, to: &str) {
    for change in changes {
        match change {
            ToolChange::Replace { tools } => rename_entries(tools, from, to),
            ToolChange::Edit { add, remove } => {
                rename_entries(add, from, to);
                for reference in remove {
                    rename_ref(reference, from, to);
                }
            }
        }
    }
}

fn rename_node(node: &mut Node, from: &str, to: &str) {
    match &mut node.kind {
        Kind::ToolCall(call) if call.namespace.is_none() && call.name == from => {
            to.clone_into(&mut call.name);
        }
        Kind::ToolResult(result)
            if result.namespace.is_none() && result.name.as_deref() == Some(from) =>
        {
            result.name = Some(to.to_owned());
        }
        Kind::ConfigUpdate(update) => rename_changes(update.tools.as_mut_slice(), from, to),
        Kind::Compaction(compaction) => rename_changes(&mut compaction.tool_changes, from, to),
        _ => {}
    }
}

fn rename_in_request(request: &mut Request, from: &str, to: &str) {
    for tool in &mut request.tools {
        rename_tool_def(tool, from, to);
    }
    match &mut request.tool_choice {
        Some(ToolChoice::Tool { tool }) => rename_ref(tool, from, to),
        Some(ToolChoice::Allowed { tools, .. }) => {
            for tool in tools {
                rename_ref(tool, from, to);
            }
        }
        _ => {}
    }
    let holds_name = |node: &Node| match &node.kind {
        Kind::ToolCall(call) => call.name == from,
        Kind::ToolResult(result) => result.name.as_deref() == Some(from),
        Kind::ConfigUpdate(_) | Kind::Compaction(_) => true,
        _ => false,
    };
    let nodes = request.input.nodes.iter_mut();
    for node in nodes.filter(|node| holds_name(node)) {
        rename_node(node, from, to);
    }
}
