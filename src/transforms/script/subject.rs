//! What a script works on: the request itself, or one node of a response.
//!
//! A script changes the real values through these functions, so nothing that it leaves alone is
//! ever copied, and a wrong path or value fails on the line that wrote it.

use super::super::ToolRenames;
use super::super::fields;
use super::super::output::Opening;
use crate::payload;
use crate::urp::{Kind, Message, Node, Request, Role, Schema, SchemaDialect, Tool, ToolSpec};
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::Read;

type Outcome<T> = Result<T, String>;

#[derive(Default)]
pub struct Subject {
    request: Request,
    renames: ToolRenames,
    is_request: bool,
    /// The id of each node. A script can hold on to a node while others come and go.
    ids: Vec<u32>,
    next_id: u32,
}

impl Subject {
    pub fn of_request(request: Request, renames: ToolRenames) -> Self {
        let count = request.input.nodes.len() as u32;
        Self {
            request,
            renames,
            is_request: true,
            ids: (0..count).collect(),
            next_id: count,
        }
    }

    pub fn of_node(node: Node) -> Self {
        let mut subject = Self::default();
        subject.request.input.nodes.push(node);
        subject.ids.push(0);
        subject.next_id = 1;
        subject
    }

    pub fn into_parts(self) -> (Request, ToolRenames) {
        (self.request, self.renames)
    }

    /// The only node, unless the script removed it.
    pub fn into_node(self) -> Option<Node> {
        self.request.input.nodes.into_iter().next()
    }

    fn at(&self, id: u32) -> Outcome<usize> {
        let at = self.ids.iter().position(|known| *known == id);
        at.ok_or_else(|| "the node was removed".to_owned())
    }

    fn node(&self, id: u32) -> Outcome<&Node> {
        self.at(id).map(|at| &self.request.input.nodes[at])
    }

    fn node_mut(&mut self, id: u32) -> Outcome<&mut Node> {
        let at = self.at(id)?;
        Ok(&mut self.request.input.nodes[at])
    }

    /// A list with the value, or an empty one, because a script cannot parse `undefined`.
    pub fn get(&mut self, path: &str) -> Outcome<String> {
        let value = fields::get(&mut self.request, path)?;
        Ok(Value::from_iter(value).to_string())
    }

    pub fn set(&mut self, path: &str, value: &str) -> Outcome<()> {
        let value = serde_json::from_str(value).map_err(|error| error.to_string())?;
        fields::set(&mut self.request, path, value)
    }

    pub fn remove(&mut self, path: &str) -> Outcome<()> {
        fields::check(path)?;
        fields::remove(&mut self.request, path)
    }

    pub fn nodes(&self) -> String {
        let nodes = self.ids.iter().zip(&self.request.input.nodes);
        let facts = nodes.map(|(id, node)| json!([id, facts(node)]));
        Value::from_iter(facts).to_string()
    }

    pub fn insert(&mut self, index: usize, role: String, text: String) -> Outcome<String> {
        let role = Role::from(role);
        if matches!(role, Role::Tool | Role::Other(_)) {
            return Err(format!("a text cannot have the role `{}`", role.as_str()));
        }
        let index = index.min(self.ids.len());
        let node = Node::text(role, text);
        let entry = json!([self.next_id, facts(&node)]);
        self.request.input.insert(index, node);
        self.ids.insert(index, self.next_id);
        self.next_id += 1;
        Ok(entry.to_string())
    }

    pub fn role(&self, id: u32) -> Outcome<String> {
        Ok(self.node(id)?.role.as_str().to_owned())
    }

    pub fn set_role(&mut self, id: u32, role: String) -> Outcome<()> {
        if !self.is_request {
            return Err("cannot change the role of a response node".to_owned());
        }
        let role = Role::from(role);
        if matches!(role, Role::Tool | Role::Other(_)) {
            return Err(format!("a text cannot have the role `{}`", role.as_str()));
        }
        let at = self.at(id)?;
        if !matches!(self.request.input.nodes[at].kind, Kind::Text(_)) {
            return Err(format!(
                "cannot change the role of a {} node",
                Opening::of(&self.request.input.nodes[at]).kind
            ));
        }
        if self.request.input.nodes[at].role == role {
            return Ok(());
        }
        // Detach from the original message (such as Place::Instructions) and split any trailing
        // run of that message so message runs remain contiguous.
        if let Some(old_msg) = self.request.input.nodes[at].msg.take() {
            let has_before = at > 0 && self.request.input.nodes[at - 1].msg == Some(old_msg);
            let has_after = self
                .request
                .input
                .nodes
                .get(at + 1)
                .is_some_and(|next| next.msg == Some(old_msg));
            if has_before && has_after {
                let place = self
                    .request
                    .input
                    .messages
                    .get(old_msg.0 as usize)
                    .map(|msg| msg.place)
                    .unwrap_or_default();
                let tail = self.request.input.open(Message {
                    place,
                    ..Message::default()
                });
                for later in self.request.input.nodes[at + 1..]
                    .iter_mut()
                    .take_while(|later| later.msg == Some(old_msg))
                {
                    later.msg = Some(tail);
                }
            }
        }
        let node = &mut self.request.input.nodes[at];
        node.role = role;
        node.native = None;
        Ok(())
    }

    pub fn remove_node(&mut self, id: u32) -> Outcome<()> {
        let at = self.at(id)?;
        self.ids.remove(at);
        self.request.input.nodes.remove(at);
        Ok(())
    }

    pub fn text(&self, id: u32) -> Outcome<Option<String>> {
        let Some(text) = words(self.node(id)?) else {
            return Ok(None);
        };
        if payload::has_large_text(&text) {
            return Err("the text is too large, read it in pieces with read()".to_owned());
        }
        Ok(Some(text))
    }

    pub fn size(&self, id: u32) -> Outcome<usize> {
        Ok(words(self.node(id)?).map_or(0, |text| payload::text_len(&text)))
    }

    pub fn read(&self, id: u32, offset: u64, length: usize) -> Outcome<Vec<u8>> {
        const MOST: usize = 65_536;
        let text = words(self.node(id)?).unwrap_or_default();
        let read = || {
            let mut reader = payload::text_reader(&text)?;
            std::io::copy(&mut reader.by_ref().take(offset), &mut std::io::sink())?;
            let mut bytes = Vec::with_capacity(length.min(MOST));
            reader
                .take(length.min(MOST) as u64)
                .read_to_end(&mut bytes)?;
            Ok(bytes)
        };
        read().map_err(|error: std::io::Error| error.to_string())
    }

    pub fn set_text(&mut self, id: u32, text: String) -> Outcome<()> {
        let node = self.node_mut(id)?;
        if let Kind::ToolResult(result) = &mut node.kind {
            result.output = vec![Node::text(Role::Tool, text)];
            return Ok(());
        }
        let changed = node.set_text(text);
        changed
            .then_some(())
            .ok_or_else(|| format!("a {} has no text to change", Opening::of(node).kind))
    }

    pub fn arguments(&self, id: u32) -> Outcome<Option<String>> {
        Ok(match &self.node(id)?.kind {
            Kind::ToolCall(call) => call.arguments.clone(),
            Kind::BuiltinCall(call) => call.arguments.clone(),
            _ => None,
        })
    }

    pub fn set_arguments(&mut self, id: u32, arguments: String) -> Outcome<()> {
        match &mut self.node_mut(id)?.kind {
            Kind::ToolCall(call) => call.arguments = Some(arguments),
            Kind::BuiltinCall(call) => call.arguments = Some(arguments),
            _ => return Err("only a call has arguments".to_owned()),
        }
        Ok(())
    }

    pub fn tools(&self) -> String {
        let tools = self.request.tools.iter().map(|tool| {
            let kind = match &tool.spec {
                ToolSpec::Function { .. } => "function",
                ToolSpec::Custom { .. } => "custom",
                ToolSpec::Namespace { .. } => "namespace",
                ToolSpec::Builtin { tool, .. } => tool.as_str(),
            };
            json!({"type": kind, "name": tool.name, "description": tool.description})
        });
        Value::from_iter(tools).to_string()
    }

    pub fn add_tool(&mut self, tool: &str) -> Outcome<()> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct New {
            name: String,
            description: Option<String>,
            parameters: Option<Value>,
            strict: Option<bool>,
        }
        let New {
            name,
            description,
            parameters,
            strict,
        } = serde_json::from_str(tool).map_err(|error| format!("not a tool: {error}"))?;
        self.request.tools.push(Tool {
            name: Some(name),
            description,
            spec: ToolSpec::Function {
                parameters: parameters.map(|value| Schema {
                    dialect: SchemaDialect::JsonSchema,
                    value,
                }),
                output_schema: None,
                strict,
            },
            callers: Vec::new(),
            deferred: None,
            detached: None,
            cache: None,
            group: None,
            native: None,
        });
        Ok(())
    }

    /// Removes a tool by its name, or a tool of the provider by its type.
    pub fn remove_tool(&mut self, name: &str) {
        self.request.tools.retain(|tool| {
            let is_builtin =
                matches!(&tool.spec, ToolSpec::Builtin { tool, .. } if tool.as_str() == name);
            !is_builtin && tool.name.as_deref() != Some(name)
        });
    }

    pub fn rename_tool(&mut self, from: &str, to: &str) -> Outcome<()> {
        if !self.is_request {
            return Err("renameTool() only works in request()".to_owned());
        }
        self.renames.apply(&mut self.request, from, to)
    }
}

/// What a script can know about a node without its content.
pub fn opening_facts(opening: &Opening<'_>) -> Value {
    json!({
        "type": opening.kind,
        "role": opening.role,
        "name": opening.name,
        "agent": opening.agent,
    })
}

fn facts(node: &Node) -> Value {
    opening_facts(&Opening::of(node))
}

/// The words of a node. A list of parts is one text with empty lines in between.
fn words(node: &Node) -> Option<String> {
    let join = |parts: Vec<&str>| parts.join("\n\n");
    match &node.kind {
        Kind::Text(text) => Some(text.text.clone()),
        Kind::Refusal(refusal) => Some(refusal.text.clone()),
        Kind::Reasoning(reasoning) => {
            let parts = reasoning.summary.iter().chain(&reasoning.text);
            Some(join(parts.map(|part| part.text.as_str()).collect()))
        }
        Kind::ToolResult(result) => {
            let texts = result.output.iter().filter_map(|part| match &part.kind {
                Kind::Text(text) => Some(text.text.as_str()),
                _ => None,
            });
            Some(join(texts.collect()))
        }
        _ => None,
    }
}
