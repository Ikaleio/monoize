//! Fits the tools of a request to what the upstream can name.
//!
//! Only Responses has namespaces, and only Chat and Responses have tools with free text. For any
//! other upstream a tool in a namespace gets a plain name, and a tool with free text becomes a
//! function with one string. [`Aliases`] knows the way back for the calls in the response.

pub(super) mod discovery;
mod patch;
mod restore;

use crate::urp::{
    AllowedMode, CustomFormat, Kind, Losses, Node, Owner, Protocol, Request, Schema, SchemaDialect,
    Tool, ToolCall, ToolChange, ToolChoice, ToolEntry, ToolRef, ToolResult, ToolSpec, ToolSyntax,
    capabilities::{CustomToolsLowering, ResolvedModelCapabilities, validate_tool_name_aliases},
    tool_call_json::serialize_tool_call_json,
};
use restore::Restore;
use serde_json::json;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::LazyLock;
use xxhash_rust::xxh3::xxh3_64;

/// The tool whose text a model often gets slightly wrong.
const APPLY_PATCH: &str = "apply_patch";

/// The names that an upstream keeps for itself, for a channel that asks for aliases without a list
/// of its own.
static RESERVED: LazyLock<BTreeMap<String, String>> =
    LazyLock::new(|| BTreeMap::from([("view_image".to_owned(), "client_view_image".to_owned())]));

/// The longest name that every protocol accepts.
const NAME_LIMIT: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ToolId {
    namespace: Option<String>,
    name: String,
}

/// The tools that the upstream knows by another name or syntax than the client.
#[derive(Debug, Clone, Default)]
pub struct Aliases(HashMap<ToolId, Original>);

#[derive(Debug, Clone)]
struct Original {
    id: ToolId,
    /// The client declared the tool with free text, and the upstream got a function.
    is_custom: bool,
    /// The text is a patch to correct.
    is_patch: bool,
    is_search: bool,
}

impl Aliases {
    /// The rule that gives the calls of the response back their names and their syntax.
    pub fn restore(self) -> Box<dyn crate::transforms::output::OutputRule> {
        Box::new(Restore::new(self))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Rewrites whatever the protocol `target` cannot name. The names depend only on the tools of the
/// request, so that the start of the prompt stays the same from turn to turn.
pub fn lower(request: &mut Request, target: Protocol, losses: &mut Losses) -> Aliases {
    lower_with(request, target, Settings::default(), losses)
}

/// What a channel asks for beyond the protocol.
#[derive(Clone, Copy, Default)]
pub(super) struct Settings<'a> {
    pub functions: Option<&'a CustomToolsLowering>,
    pub renamed: Option<&'a BTreeMap<String, String>>,
    pub client_search: Option<&'a str>,
}

impl<'a> Settings<'a> {
    pub fn of(caps: &'a ResolvedModelCapabilities) -> Result<Self, &'static str> {
        if let Some(functions) = &caps.custom_tools_lowering {
            functions.validate()?;
        }
        if let Some(aliases) = &caps.tool_name_aliases {
            validate_tool_name_aliases(aliases)?;
        }
        Ok(Self {
            functions: caps.custom_tools_lowering.as_ref(),
            renamed: caps.tool_name_aliases.as_ref(),
            client_search: None,
        })
    }

    fn asks_function(&self, name: &str) -> bool {
        self.functions.is_some_and(|wanted| match &wanted.names {
            None => name == APPLY_PATCH,
            Some(names) => names.iter().any(|known| known == "*" || known == name),
        })
    }
}

pub(super) fn lower_with(
    request: &mut Request,
    target: Protocol,
    settings: Settings<'_>,
    losses: &mut Losses,
) -> Aliases {
    if target == Protocol::Responses && settings.functions.is_none() && settings.renamed.is_none() {
        return Aliases::default();
    }
    let mut lowering = Lowering {
        target,
        settings,
        has_namespaces: target == Protocol::Responses,
        has_custom: matches!(target, Protocol::Responses | Protocol::ChatCompletion),
        members: HashMap::new(),
        names: HashMap::new(),
        taken: HashSet::new(),
        aliases: HashMap::new(),
        calls: HashMap::new(),
        losses,
    };
    lowering.survey(request);
    request.tools = lowering.tools(std::mem::take(&mut request.tools));
    if let Some(choice) = request.tool_choice.take() {
        request.tool_choice = Some(lowering.choice(choice));
    }
    for node in &mut request.input.nodes {
        lowering.node(node);
    }
    Aliases(lowering.aliases)
}

struct Lowering<'a> {
    target: Protocol,
    settings: Settings<'a>,
    has_namespaces: bool,
    has_custom: bool,
    /// The tools of each namespace.
    members: HashMap<String, Vec<(String, ToolSyntax)>>,
    /// The plain names of tools in namespaces, and every plain name in use.
    names: HashMap<ToolId, String>,
    taken: HashSet<String>,
    aliases: HashMap<ToolId, Original>,
    /// The calls so far that got another name or syntax, for their results.
    calls: HashMap<String, (ToolId, bool)>,
    losses: &'a mut Losses,
}

fn changes(node: &Node) -> &[ToolChange] {
    match &node.kind {
        Kind::ConfigUpdate(update) => update.tools.as_slice(),
        Kind::Compaction(compaction) => &compaction.tool_changes,
        _ => &[],
    }
}

impl Lowering<'_> {
    /// Finds every tool first, because a name may only be given once.
    fn survey(&mut self, request: &Request) {
        if self.has_namespaces {
            return;
        }
        let mut found = Vec::new();
        for tool in &request.tools {
            self.find(tool, None, &mut found);
        }
        for change in request.input.iter().flat_map(changes) {
            let (ToolChange::Replace { tools: entries } | ToolChange::Edit { add: entries, .. }) =
                change;
            for entry in entries {
                if let ToolEntry::Define(tool) = entry {
                    self.find(tool, None, &mut found);
                }
            }
        }
        for id in found {
            self.plain_name(&id);
        }
    }

    fn find(&mut self, tool: &Tool, namespace: Option<&str>, found: &mut Vec<ToolId>) {
        let syntax = match &tool.spec {
            ToolSpec::Namespace { tools } => {
                for member in tools {
                    self.find(member, tool.name.as_deref(), found);
                }
                return;
            }
            ToolSpec::Custom { .. } => ToolSyntax::Custom,
            ToolSpec::Function { .. } => ToolSyntax::Function,
            ToolSpec::Builtin { .. } => {
                self.taken.extend(tool.name.clone());
                return;
            }
        };
        let Some(name) = tool.name.clone() else {
            return;
        };
        let Some(namespace) = namespace else {
            self.taken.insert(name);
            return;
        };
        let members = self.members.entry(namespace.to_owned()).or_default();
        if members.iter().all(|(known, _)| *known != name) {
            members.push((name.clone(), syntax));
        }
        found.push(ToolId {
            namespace: Some(namespace.to_owned()),
            name,
        });
    }

    /// The plain name of a tool in a namespace.
    fn plain_name(&mut self, id: &ToolId) -> String {
        if let Some(known) = self.names.get(id) {
            return known.clone();
        }
        let full = format!(
            "{}_{}",
            id.namespace.as_deref().unwrap_or_default(),
            id.name
        );
        let is_allowed = |letter: char| letter.is_ascii_alphanumeric() || "_-".contains(letter);
        let mut name: String = full
            .chars()
            .map(|letter| if is_allowed(letter) { letter } else { '_' })
            .collect();
        // The mark depends on nothing but the tool, unless even that name is taken.
        let mut salt = 0;
        while name.len() > NAME_LIMIT || self.taken.contains(&name) {
            let mark = format!(
                "_{:08x}",
                xxh3_64(format!("{salt}{full}").as_bytes()) as u32
            );
            name.truncate(NAME_LIMIT - 2 * mark.len());
            name.push_str(&mark);
            salt += 1;
        }
        self.taken.insert(name.clone());
        self.names.insert(id.clone(), name.clone());
        name
    }

    /// How the upstream knows a tool of the client, and whether its free text becomes a function.
    fn known_as(&mut self, id: &ToolId, syntax: ToolSyntax) -> (ToolId, bool) {
        let becomes_function = syntax == ToolSyntax::Custom
            && (!self.has_custom || self.settings.asks_function(&id.name));
        let name = match (&id.namespace, self.settings.renamed) {
            (Some(_), _) if !self.has_namespaces => self.plain_name(id),
            (None, Some(renamed)) => {
                let renamed = if renamed.is_empty() {
                    &*RESERVED
                } else {
                    renamed
                };
                renamed.get(&id.name).unwrap_or(&id.name).clone()
            }
            _ => id.name.clone(),
        };
        let namespace = id.namespace.clone().filter(|_| self.has_namespaces);
        let known = ToolId { namespace, name };
        let is_patch = id.name == APPLY_PATCH && self.settings.asks_function(APPLY_PATCH);
        if known != *id || becomes_function || (is_patch && syntax == ToolSyntax::Custom) {
            self.aliases
                .entry(known.clone())
                .or_insert_with(|| Original {
                    id: id.clone(),
                    is_custom: becomes_function,
                    is_patch,
                    is_search: false,
                });
        }
        (known, becomes_function)
    }

    fn tools(&mut self, tools: Vec<Tool>) -> Vec<Tool> {
        let mut lowered = Vec::with_capacity(tools.len());
        for tool in tools {
            self.tool(tool, None, &mut lowered);
        }
        lowered
    }

    fn tool(&mut self, mut tool: Tool, namespace: Option<&str>, lowered: &mut Vec<Tool>) {
        let syntax = match &mut tool.spec {
            ToolSpec::Namespace { tools } if self.has_namespaces => {
                let mut members = Vec::with_capacity(tools.len());
                for member in std::mem::take(tools) {
                    self.tool(member, tool.name.as_deref(), &mut members);
                }
                *tools = members;
                lowered.push(tool);
                return;
            }
            ToolSpec::Namespace { tools } => {
                if tool.description.is_some() {
                    self.losses.add(Owner::Tool, None, "namespace.description");
                }
                let before = lowered.len();
                for member in std::mem::take(tools) {
                    self.tool(member, tool.name.as_deref(), lowered);
                }
                if let Some(last) = lowered[before..].last_mut() {
                    last.cache = last.cache.take().or(tool.cache);
                }
                return;
            }
            ToolSpec::Function { .. } => ToolSyntax::Function,
            ToolSpec::Custom { .. } => ToolSyntax::Custom,
            ToolSpec::Builtin { .. } => return lowered.push(tool),
        };
        let Some(name) = tool.name.take() else {
            return lowered.push(tool);
        };
        let id = ToolId {
            namespace: namespace.map(str::to_owned),
            name,
        };
        let (known, becomes_function) = self.known_as(&id, syntax);
        // A namespace that is declared twice names each of its tools once.
        let is_repeated = id.namespace.is_some()
            && !self.has_namespaces
            && lowered
                .iter()
                .any(|tool| tool.name.as_ref() == Some(&known.name));
        if is_repeated {
            return;
        }
        if becomes_function {
            self.make_function(&id.name, &mut tool);
        }
        tool.name = Some(known.name);
        lowered.push(tool);
    }

    fn make_function(&mut self, name: &str, tool: &mut Tool) {
        if let ToolSpec::Custom {
            format: Some(CustomFormat::Grammar { syntax, definition }),
        } = &tool.spec
        {
            // The upstream can follow the grammar but cannot enforce it. The client still
            // parses the original text and supplies any diagnostic to the next turn.
            let description = tool.description.get_or_insert_default();
            if !description.is_empty() {
                description.push_str("\n\n");
            }
            description.push_str("Pass the free-form text in the input string, with no extra wrapper inside it. It must match this ");
            description.push_str(syntax);
            description.push_str(" grammar:\n");
            description.push_str(definition);
            self.losses.add(Owner::Tool, None, "format");
        }
        let mut input = json!({"type": "string"});
        if name == APPLY_PATCH && self.settings.asks_function(name) {
            input["description"] = patch::DOCUMENT.into();
            tool.description = Some(patch::describe(tool.description.take()));
        }
        tool.spec = ToolSpec::Function {
            parameters: Some(Schema {
                dialect: SchemaDialect::JsonSchema,
                value: json!({
                    "type": "object",
                    "properties": {"input": input},
                    "required": ["input"],
                    "additionalProperties": false,
                }),
            }),
            output_schema: None,
            strict: None,
        };
        tool.native = None;
    }

    fn choice(&mut self, choice: ToolChoice) -> ToolChoice {
        match choice {
            ToolChoice::Tool { tool } => {
                let mut tools = self.reference(tool);
                match tools.len() {
                    1 => ToolChoice::Tool {
                        tool: tools.remove(0),
                    },
                    _ => ToolChoice::Allowed {
                        mode: AllowedMode::Required,
                        tools,
                    },
                }
            }
            ToolChoice::Allowed { mode, tools } => ToolChoice::Allowed {
                mode,
                tools: self.references(tools),
            },
            other => other,
        }
    }

    fn references(&mut self, references: Vec<ToolRef>) -> Vec<ToolRef> {
        let references = references.into_iter();
        references.flat_map(|tool| self.reference(tool)).collect()
    }

    fn reference(&mut self, reference: ToolRef) -> Vec<ToolRef> {
        match reference {
            ToolRef::Client {
                name,
                namespace,
                syntax,
            } => {
                let id = ToolId { namespace, name };
                let (known, becomes_function) = self.known_as(&id, syntax);
                vec![ToolRef::Client {
                    name: known.name,
                    namespace: known.namespace,
                    syntax: match becomes_function {
                        true => ToolSyntax::Function,
                        false => syntax,
                    },
                }]
            }
            ToolRef::Namespace { name } if self.members.contains_key(&name) => {
                let members = self.members[&name].clone();
                let member = |(member, syntax)| ToolRef::Client {
                    name: member,
                    namespace: Some(name.clone()),
                    syntax,
                };
                self.references(members.into_iter().map(member).collect())
            }
            other => vec![other],
        }
    }

    fn entries(&mut self, entries: Vec<ToolEntry>) -> Vec<ToolEntry> {
        let mut lowered = Vec::with_capacity(entries.len());
        for entry in entries {
            match entry {
                ToolEntry::Define(tool) => {
                    let tools = self.tools(vec![*tool]).into_iter();
                    lowered.extend(tools.map(|tool| ToolEntry::Define(tool.into())));
                }
                ToolEntry::Enable(tool) => {
                    lowered.extend(self.reference(tool).into_iter().map(ToolEntry::Enable));
                }
            }
        }
        lowered
    }

    fn node(&mut self, node: &mut Node) {
        let changes = match &mut node.kind {
            Kind::ConfigUpdate(update) => update.tools.as_mut_slice(),
            Kind::Compaction(compaction) => &mut compaction.tool_changes,
            _ => &mut [],
        };
        for change in changes {
            match change {
                ToolChange::Replace { tools } => *tools = self.entries(std::mem::take(tools)),
                ToolChange::Edit { add, remove } => {
                    *add = self.entries(std::mem::take(add));
                    *remove = self.references(std::mem::take(remove));
                }
            }
        }
        // A Messages tool set looks like a namespace, and an upstream of that protocol knows it.
        let is_native = node
            .native
            .as_ref()
            .is_some_and(|native| native.origin() == self.target);
        match &mut node.kind {
            Kind::ToolCall(call) if !(is_native && call.namespace.is_some()) => self.call(call),
            Kind::ToolResult(result) if !(is_native && result.namespace.is_some()) => {
                self.result(result);
            }
            _ => {}
        }
    }

    fn call(&mut self, call: &mut ToolCall) {
        let id = ToolId {
            namespace: call.namespace.take(),
            name: std::mem::take(&mut call.name),
        };
        let (known, becomes_function) = self.known_as(&id, call.syntax);
        if becomes_function {
            let input = json!({"input": call.arguments.take().unwrap_or_default()});
            call.syntax = ToolSyntax::Function;
            call.arguments = match serialize_tool_call_json(&input) {
                Ok(arguments) => Some(arguments),
                Err(error) => {
                    // The encoder refuses a call that is still a custom one.
                    tracing::warn!(%error, "the input of a custom tool call does not fit on disk");
                    call.syntax = ToolSyntax::Custom;
                    input["input"].as_str().map(str::to_owned)
                }
            };
        }
        if let Some(call_id) = &call.call_id
            && (known != id || becomes_function)
        {
            let changed = (known.clone(), becomes_function);
            self.calls.insert(call_id.clone(), changed);
        }
        call.name = known.name;
        call.namespace = known.namespace;
    }

    /// A result follows its call. One without a call, or whose call is gone, names the tool itself.
    fn result(&mut self, result: &mut ToolResult) {
        // Search results point to the same declarations as a top-level tool change.
        if self.settings.client_search.is_some()
            && self.settings.client_search == result.name.as_deref()
        {
            self.describe_search(result);
        } else if self.settings.renamed.is_some() {
            for part in &mut result.output {
                if matches!(part.kind, Kind::ConfigUpdate(_)) {
                    self.node(part);
                }
            }
        }
        let call = result.call_id.as_ref().and_then(|id| self.calls.get(id));
        let (known, becomes_function) = match (call, result.name.take()) {
            (Some((known, becomes_function)), name) => {
                (name.map(|_| known.clone()), *becomes_function)
            }
            (None, Some(name)) => {
                let id = ToolId {
                    namespace: result.namespace.take(),
                    name,
                };
                let (known, becomes_function) = self.known_as(&id, result.syntax);
                (Some(known), becomes_function)
            }
            (None, None) => (None, !self.has_custom),
        };
        if becomes_function {
            result.syntax = ToolSyntax::Function;
        }
        if !self.has_namespaces {
            result.namespace = None;
        }
        if let Some(known) = known {
            result.name = Some(known.name);
            result.namespace = known.namespace;
        }
    }
}
