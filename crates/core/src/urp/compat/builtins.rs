//! Which provider tools an operator lets through, by their native type names.

use super::request::Refused;
use crate::urp::{
    BuiltinTool, ChatDialect, ConfigUpdate, Kind, Losses, Owner, Protocol, Request, Target, Tool,
    ToolChange, ToolChoice, ToolEntry, ToolRef, ToolSpec,
};
use serde::{Deserialize, Serialize};

/// Whether this channel has a wire representation for another protocol's hosted web search.
pub fn supports_web_search(target: Target, model: &str) -> bool {
    match target.protocol {
        Protocol::Responses | Protocol::Messages | Protocol::Gemini => true,
        Protocol::ChatCompletion => {
            target.dialect == ChatDialect::OpenRouter || model.contains("-search")
        }
        Protocol::Replicate | Protocol::OpenaiImage | Protocol::OpenrouterImage => false,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ProtocolToolRuleSet {
    #[serde(default)]
    pub exact_types: Vec<String>,
    #[serde(default)]
    pub prefixes: Vec<String>,
    /// Accepts any name that ends in a date such as `_20260318`.
    #[serde(default)]
    pub dated_versions: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtocolToolRules {
    pub responses: ProtocolToolRuleSet,
    pub messages: ProtocolToolRuleSet,
    pub chat_completion: ProtocolToolRuleSet,
    pub gemini: ProtocolToolRuleSet,
}

impl Default for ProtocolToolRules {
    fn default() -> Self {
        let set = |exact: &[&str], prefixes: &[&str], dated_versions| ProtocolToolRuleSet {
            exact_types: exact.iter().copied().map(str::to_owned).collect(),
            prefixes: prefixes.iter().copied().map(str::to_owned).collect(),
            dated_versions,
        };
        Self {
            responses: set(
                &[
                    "file_search",
                    "code_interpreter",
                    "web_search",
                    "web_search_preview",
                    "clock",
                    "video_read",
                    "mcp",
                    "namespace",
                    "tool_search",
                    "programmatic_tool_calling",
                    "image_generation",
                    "computer",
                    "computer_use_preview",
                    "local_shell",
                    "shell",
                    "apply_patch",
                ],
                &[],
                false,
            ),
            messages: set(
                &[
                    "mcp_toolset",
                    "tool_search_tool_bm25",
                    "tool_search_tool_regex",
                ],
                &[
                    "computer_",
                    "web_search_",
                    "web_fetch_",
                    "code_execution_",
                    "tool_search_tool_",
                    "bash_",
                    "text_editor_",
                    "memory_",
                    "advisor_",
                ],
                true,
            ),
            chat_completion: set(
                &["deepseek_read_url", "deepseek_web_search"],
                &["openrouter:"],
                false,
            ),
            gemini: set(
                &["web_search", "code_interpreter", "image_generation"],
                &["web_search_", "code_execution", "web_fetch"],
                false,
            ),
        }
    }
}

impl ProtocolToolRuleSet {
    pub fn accepts(&self, name: &str) -> bool {
        let is_date =
            |tail: &str| tail.len() == 8 && tail.bytes().all(|byte| byte.is_ascii_digit());
        self.exact_types.iter().any(|known| known == name)
            || self.prefixes.iter().any(|prefix| name.starts_with(prefix))
            || (self.dated_versions && name.rsplit_once('_').is_some_and(|(_, tail)| is_date(tail)))
    }
}

/// The name under which a web search goes to an upstream of another protocol.
const SEARCH_NAMES: [(Protocol, &str); 2] = [
    (Protocol::Responses, "web_search"),
    (Protocol::Messages, "web_search_20250305"),
];

impl ProtocolToolRules {
    fn accept(&self, protocol: Protocol, name: &str) -> bool {
        let rules = match protocol {
            Protocol::Responses => &self.responses,
            Protocol::Messages => &self.messages,
            Protocol::ChatCompletion => &self.chat_completion,
            Protocol::Gemini => &self.gemini,
            Protocol::OpenaiImage | Protocol::OpenrouterImage | Protocol::Replicate => {
                return false;
            }
        };
        rules.accepts(name)
    }

    /// Whether the tool reaches an upstream of `target`.
    fn let_through(
        &self,
        tool: &Tool,
        kind: &BuiltinTool,
        origin: Protocol,
        target: Protocol,
    ) -> bool {
        let layout = tool
            .native
            .as_ref()
            .and_then(|native| native.layout(origin));
        let name = layout.and_then(|layout| layout.token("type", |_| true));
        // A tool without a type is a member of the request, such as `web_search_options` of Chat.
        let is_known = name.is_none_or(|name| self.accept(origin, name));
        if origin == target {
            // The other protocols name each tool that they add, and Chat vendors invent their own.
            return target != Protocol::ChatCompletion || is_known;
        }
        if !is_known || !has_counterpart(kind, target) {
            return false;
        }
        match SEARCH_NAMES
            .iter()
            .find(|(protocol, _)| *protocol == target)
        {
            Some((_, name)) => self.accept(target, name),
            None if target == Protocol::Gemini => {
                self.accept(target, name.unwrap_or(kind.as_str()))
            }
            None => true,
        }
    }
}

fn has_counterpart(kind: &BuiltinTool, target: Protocol) -> bool {
    match kind {
        BuiltinTool::WebSearch => true,
        BuiltinTool::CodeExecution | BuiltinTool::WebFetch => target == Protocol::Gemini,
        // An image endpoint does what the tool does, and reads its options and its mask.
        BuiltinTool::ImageGeneration => matches!(
            target,
            Protocol::Gemini
                | Protocol::OpenaiImage
                | Protocol::OpenrouterImage
                | Protocol::Replicate
        ),
        _ => false,
    }
}

pub(crate) fn is_search(tool: &Tool) -> bool {
    matches!(
        tool.spec,
        ToolSpec::Builtin {
            tool: BuiltinTool::WebSearch,
            ..
        }
    )
}

#[derive(Default)]
pub(crate) struct Searches<'a> {
    declarations: Vec<&'a Tool>,
    other_tools: bool,
}

impl<'a> Searches<'a> {
    fn visit(&mut self, tool: &'a Tool) {
        match &tool.spec {
            ToolSpec::Namespace { tools } => tools.iter().for_each(|tool| self.visit(tool)),
            _ if is_search(tool) => self.declarations.push(tool),
            _ => self.other_tools = true,
        }
    }

    pub(crate) fn of(request: &'a Request) -> Self {
        let mut found = Self::default();
        request.tools.iter().for_each(|tool| found.visit(tool));
        for node in request.input.iter() {
            let Kind::ConfigUpdate(update) = &node.kind else {
                continue;
            };
            let Some(ToolChange::Replace { tools } | ToolChange::Edit { add: tools, .. }) =
                &update.tools
            else {
                continue;
            };
            for entry in tools {
                if let ToolEntry::Define(tool) = entry {
                    found.visit(tool);
                }
            }
        }
        found
    }

    pub(crate) fn required(&self, choice: Option<&ToolChoice>) -> bool {
        if self.declarations.is_empty() {
            return false;
        }
        // An auxiliary search request often uses auto. Without any other tool, a plain answer
        // could then be mistaken for an actual lookup.
        if !self.other_tools {
            return true;
        }
        let names_search = |reference: &ToolRef| {
            matches!(
                reference,
                ToolRef::Builtin {
                    tool: BuiltinTool::WebSearch,
                    ..
                }
            )
        };
        match choice {
            Some(ToolChoice::Tool { tool }) => names_search(tool),
            Some(ToolChoice::Allowed { tools, .. }) => {
                !tools.is_empty() && tools.iter().all(names_search)
            }
            _ => false,
        }
    }
}

/// Never turn a cache-only or index-only request into a live search, or a domain restriction
/// into an unrestricted search. Only Responses can select a non-live source.
fn can_search(tool: &Tool, target: Target, model: &str, rules: &ProtocolToolRules) -> bool {
    let ToolSpec::Builtin {
        tool: BuiltinTool::WebSearch,
        origin,
        search,
        ..
    } = &tool.spec
    else {
        return true;
    };
    if !rules.let_through(tool, &BuiltinTool::WebSearch, *origin, target.protocol) {
        return false;
    }
    if target.protocol == Protocol::ChatCompletion && *origin == target.protocol {
        let name = tool
            .native
            .as_ref()
            .and_then(|native| native.layout(*origin))
            .and_then(|layout| layout.token("type", |_| true));
        return name.is_none_or(|name| target.dialect.runs(name));
    }
    if target.protocol == *origin || target.protocol == Protocol::Responses {
        return true;
    }
    if !supports_web_search(target, model) {
        return false;
    }
    let Some(options) = search else { return true };
    if options.external_web_access == Some(false) || options.indexed_web_access == Some(true) {
        return false;
    }
    let domains = !options.allowed_domains.is_empty() || !options.blocked_domains.is_empty();
    !domains
        || target.protocol == Protocol::Messages
        || (target.protocol == Protocol::ChatCompletion
            && target.dialect == ChatDialect::OpenRouter)
}

fn unavailable() -> Refused {
    Refused::incapable(
        "unsupported_web_search",
        "No Channel for this model can search the web with these settings. Turn off web search or choose another model.",
    )
}

impl Searches<'_> {
    /// Select search-capable channels before the dispatch budget or socket warmup is decided.
    /// Returns whether the original controls should be kept when forwarding the request.
    pub(crate) fn select<C>(
        &self,
        candidates: &mut Vec<C>,
        required: bool,
        route: impl Fn(&C) -> Option<(Target, &str, &ProtocolToolRules)>,
    ) -> Result<bool, Refused> {
        if candidates.is_empty() || self.declarations.is_empty() {
            return Ok(true);
        }
        // A remote gateway makes its own choice of channel.
        let capable = |candidate: &C| {
            route(candidate).is_none_or(|(target, model, rules)| {
                self.declarations
                    .iter()
                    .all(|tool| can_search(tool, target, model, rules))
            })
        };
        if candidates.iter().any(capable) {
            // An incompatible channel must not consume the provider's dispatch budget.
            candidates.retain(capable);
            return Ok(true);
        }
        if required {
            return Err(unavailable());
        }
        Ok(false)
    }

    pub(crate) fn omit(request: &mut Request, counting: bool) {
        retain(request, |tool, _| !is_search(tool));
        let mut losses = Losses::default();
        cleanup(request, &[BuiltinTool::WebSearch], &mut losses);
        tracing::warn!(model = %request.model, ?losses, counting, "no channel supports the requested web search; omitted tool");
    }
}

/// Removes the provider tools that do not reach the target, and what the choice says about them.
pub(super) fn filter(
    request: &mut Request,
    target: Target,
    rules: &ProtocolToolRules,
    losses: &mut Losses,
) -> Result<(), Refused> {
    let mut filter = Filter {
        target,
        unavailable: false,
        rules,
        gone: Vec::new(),
    };
    retain(request, |tool, model| filter.keeps(tool, model));
    if filter.unavailable {
        return Err(unavailable());
    }
    cleanup(request, &filter.gone, losses);
    Ok(())
}

fn retain(request: &mut Request, mut keep: impl FnMut(&Tool, &str) -> bool) {
    fn member(tool: &mut Tool, keep: &mut impl FnMut(&Tool) -> bool) -> bool {
        let ToolSpec::Namespace { tools } = &mut tool.spec else {
            return keep(tool);
        };
        let was_empty = tools.is_empty();
        tools.retain_mut(|member_tool| member(member_tool, keep));
        was_empty || !tools.is_empty()
    }
    let mut keep = |tool: &Tool| keep(tool, &request.model);
    request.tools.retain_mut(|tool| member(tool, &mut keep));
    let nodes = request.input.nodes.iter_mut();
    for node in nodes.filter(|node| matches!(node.kind, Kind::ConfigUpdate(_))) {
        let Kind::ConfigUpdate(update) = &mut node.kind else {
            continue;
        };
        let ConfigUpdate {
            tools: Some(ToolChange::Replace { tools } | ToolChange::Edit { add: tools, .. }),
            ..
        } = &mut **update
        else {
            continue;
        };
        tools.retain_mut(|entry| match entry {
            ToolEntry::Define(tool) => member(tool, &mut keep),
            ToolEntry::Enable(_) => true,
        });
    }
}

fn cleanup(request: &mut Request, gone: &[BuiltinTool], losses: &mut Losses) {
    if gone.is_empty() {
        return;
    }
    for kind in gone {
        losses.add(Owner::Tool, None, kind.as_str());
    }
    // Without the provider's search tool there is nobody left to load its declarations.
    if gone.contains(&BuiltinTool::ToolSearch) {
        for tool in &mut request.tools {
            tool.deferred = None;
        }
    }
    let left = |kind: &BuiltinTool| {
        let is_same =
            |tool: &Tool| matches!(&tool.spec, ToolSpec::Builtin { tool, .. } if tool == kind);
        request.tools.iter().any(is_same)
    };
    let dangles = |reference: &ToolRef| matches!(reference, ToolRef::Builtin { tool, .. } if gone.contains(tool) && !left(tool));
    let choice = request.tool_choice.take();
    request.tool_choice = match choice {
        _ if request.tools.is_empty() => None,
        Some(ToolChoice::Tool { tool }) if dangles(&tool) => Some(ToolChoice::Auto),
        Some(ToolChoice::Allowed { mode, mut tools }) => {
            tools.retain(|tool| !dangles(tool));
            Some(if tools.is_empty() {
                ToolChoice::None
            } else {
                ToolChoice::Allowed { mode, tools }
            })
        }
        choice => choice,
    };
}

struct Filter<'a> {
    target: Target,
    unavailable: bool,
    rules: &'a ProtocolToolRules,
    gone: Vec<BuiltinTool>,
}

impl Filter<'_> {
    fn keeps(&mut self, tool: &Tool, model: &str) -> bool {
        let ToolSpec::Builtin {
            tool: kind, origin, ..
        } = &tool.spec
        else {
            return true;
        };
        if *kind == BuiltinTool::WebSearch {
            self.unavailable |= !can_search(tool, self.target, model, self.rules);
            return true;
        }
        let keeps = self
            .rules
            .let_through(tool, kind, *origin, self.target.protocol);
        if !keeps {
            self.gone.push(kind.clone());
        }
        keeps
    }
}
