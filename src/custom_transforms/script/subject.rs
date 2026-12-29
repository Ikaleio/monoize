//! What a script works on: the request itself, or one node of a response.
//!
//! A script changes the real values through these functions, so nothing that it leaves alone is
//! ever copied, and a wrong path or value fails on the line that wrote it.

use monoize_core::payload;
use monoize_core::transforms::ToolRenames;
use monoize_core::transforms::fields;
use monoize_core::transforms::output::Opening;
use monoize_core::urp::{
    Kind, Message, Node, Request, Role, Schema, SchemaDialect, Shared, Tool, ToolSpec,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::Read;

type Outcome<T> = Result<T, String>;

/// The most bytes of a text that a script gets at once. A few of them fit into the default sandbox.
const MOST_TEXT: usize = 4 * 1024 * 1024;

#[derive(Default)]
pub struct Subject {
    request: Request,
    renames: ToolRenames,
    is_request: bool,
    /// The id of each node. A script can hold on to a node while others come and go.
    ids: Vec<u32>,
    /// Where the node with each id is. `None` for one that the script removed.
    places: Vec<Option<u32>>,
    /// Whether removed nodes are still in the list. Each removal would move all later nodes, so
    /// they leave it together, see [`Subject::settle`].
    has_removed: bool,
}

impl Subject {
    pub fn of_request(request: Request, renames: ToolRenames) -> Self {
        let count = request.input.nodes.len() as u32;
        let ids: Vec<u32> = (0..count).collect();
        Self {
            request,
            renames,
            is_request: true,
            places: ids.iter().copied().map(Some).collect(),
            ids,
            has_removed: false,
        }
    }

    pub fn of_node(node: Node) -> Self {
        let mut subject = Self::default();
        subject.request.input.nodes.push(node.into());
        subject.ids.push(0);
        subject.places.push(Some(0));
        subject
    }

    pub fn into_parts(mut self) -> (Request, ToolRenames) {
        self.settle();
        (self.request, self.renames)
    }

    /// The only node, unless the script removed it.
    pub fn into_node(mut self) -> Option<Node> {
        self.settle();
        let node = self.request.input.nodes.into_iter().next();
        node.map(Shared::into_inner)
    }

    fn at(&self, id: u32) -> Outcome<usize> {
        let place = self.places.get(id as usize).copied().flatten();
        place
            .map(|at| at as usize)
            .ok_or_else(|| "the node was removed".to_owned())
    }

    /// Takes the removed nodes out of the list, before something depends on its order.
    fn settle(&mut self) {
        if !std::mem::take(&mut self.has_removed) {
            return;
        }
        let places = &self.places;
        let is_there = |id: &u32| places[*id as usize].is_some();
        let mut ids = self.ids.iter();
        let nodes = &mut self.request.input.nodes;
        nodes.retain(|_| ids.next().is_some_and(is_there));
        self.ids.retain(is_there);
        self.renumber();
    }

    fn renumber(&mut self) {
        for (at, id) in (0..).zip(&self.ids) {
            self.places[*id as usize] = Some(at);
        }
    }

    fn node(&self, id: u32) -> Outcome<&Node> {
        self.at(id).map(|at| &*self.request.input.nodes[at])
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

    pub fn nodes(&mut self) -> String {
        self.settle();
        let nodes = self.ids.iter().zip(&self.request.input.nodes);
        let facts = nodes.map(|(id, node)| json!([id, facts(node)]));
        Value::from_iter(facts).to_string()
    }

    pub fn insert(&mut self, index: usize, role: String, text: String) -> Outcome<String> {
        let role = Role::from(role);
        if matches!(role, Role::Tool | Role::Other(_)) {
            return Err(format!("a text cannot have the role `{}`", role.as_str()));
        }
        self.settle();
        let index = index.min(self.ids.len());
        let node = Node::text(role, store(text, None)?);
        let id = self.places.len() as u32;
        let entry = json!([id, facts(&node)]);
        self.request.input.insert(index, node);
        self.ids.insert(index, id);
        self.places.push(None);
        self.renumber();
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
        self.settle();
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
        self.at(id)?;
        self.places[id as usize] = None;
        self.has_removed = true;
        Ok(())
    }

    pub fn text(&self, id: u32) -> Outcome<Option<String>> {
        words(self.node(id)?).map(load).transpose()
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
        let text = store(text, words(node).as_deref())?;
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
        let arguments = match &self.node(id)?.kind {
            Kind::ToolCall(call) => &call.arguments,
            Kind::BuiltinCall(call) => &call.arguments,
            _ => return Ok(None),
        };
        arguments.clone().map(load).transpose()
    }

    pub fn set_arguments(&mut self, id: u32, arguments: String) -> Outcome<()> {
        let old = match &mut self.node_mut(id)?.kind {
            Kind::ToolCall(call) => &mut call.arguments,
            Kind::BuiltinCall(call) => &mut call.arguments,
            _ => return Err("only a call has arguments".to_owned()),
        };
        *old = Some(store(arguments, old.as_deref())?);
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
        self.settle();
        self.renames.apply(&mut self.request, from, to)
    }
}

/// The text itself, also when it is on disk.
fn load(text: String) -> Outcome<String> {
    if !payload::has_large_text(&text) {
        return Ok(text);
    }
    let size = payload::text_len(&text);
    if size > MOST_TEXT {
        return Err(format!(
            "a text of {size} bytes is too large, read it in pieces with read()"
        ));
    }
    let mut whole = String::with_capacity(size);
    let read = payload::text_reader(&text).and_then(|mut text| text.read_to_string(&mut whole));
    read.map(|_| whole).map_err(|error| error.to_string())
}

/// Puts a text back to where the old one was, so that a script which edits many large ones does not
/// bring them all into memory.
fn store(text: String, old: Option<&str>) -> Outcome<String> {
    let stored = match old.is_some_and(payload::has_large_text) {
        true => payload::spool_utf8(text.as_bytes()),
        false => payload::literal(text),
    };
    stored.map_err(|error| error.to_string())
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
