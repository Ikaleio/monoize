//! Which provider tools an operator lets through, by their native type names.

use super::request::Refused;
use crate::urp::{
    AllowedMode, BuiltinTool, ChatDialect, ConfigUpdate, Kind, Losses, Owner, Protocol, Request,
    Target, Tool, ToolChange, ToolChoice, ToolEntry, ToolRef, ToolSpec,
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

fn needs_search(request: &Request) -> bool {
    // An auxiliary search request often uses auto. Without any other tool, a plain answer
    // could then be mistaken for an actual lookup.
    if request.tools.iter().all(is_search) {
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
    match &request.tool_choice {
        Some(ToolChoice::Tool { tool }) => names_search(tool),
        Some(ToolChoice::Allowed {
            mode: AllowedMode::Required,
            tools,
        }) => tools.iter().all(names_search),
        _ => false,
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

/// Decide once, not on the last attempt: otherwise even a cache-only tool on a request that
/// never uses it would reverse channel priority and break affinity.
pub(crate) fn admit_search<'a>(
    request: &mut Request,
    mut candidates: impl Iterator<Item = Option<(Target, &'a str, &'a ProtocolToolRules)>>,
) -> Result<(), Refused> {
    if !request.tools.iter().any(is_search) {
        return Ok(());
    }
    // A remote gateway makes its own choice of channel.
    if candidates.any(|candidate| {
        candidate.is_none_or(|(target, model, rules)| {
            request
                .tools
                .iter()
                .all(|tool| can_search(tool, target, model, rules))
        })
    }) {
        return Ok(());
    }
    if needs_search(request) {
        return Err(unavailable());
    }
    request.tools.retain(|tool| !is_search(tool));
    let mut losses = Losses::default();
    cleanup(request, &[BuiltinTool::WebSearch], &mut losses);
    tracing::warn!(model = %request.model, ?losses, "no channel supports the requested web search; omitted optional tool");
    Ok(())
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
        model: &request.model,
        unavailable: false,
        rules,
        gone: Vec::new(),
    };
    filter.tools(&mut request.tools);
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
            ToolEntry::Define(tool) => filter.keeps(tool),
            ToolEntry::Enable(_) => true,
        });
    }
    if filter.unavailable {
        return Err(unavailable());
    }
    cleanup(request, &filter.gone, losses);
    Ok(())
}

fn cleanup(request: &mut Request, gone: &[BuiltinTool], losses: &mut Losses) {
    if gone.is_empty() {
        return;
    }
    for kind in gone {
        losses.add(Owner::Tool, None, kind.as_str());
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
            (!tools.is_empty()).then_some(ToolChoice::Allowed { mode, tools })
        }
        choice => choice,
    };
}

struct Filter<'a> {
    target: Target,
    model: &'a str,
    unavailable: bool,
    rules: &'a ProtocolToolRules,
    gone: Vec<BuiltinTool>,
}

impl Filter<'_> {
    fn tools(&mut self, tools: &mut Vec<Tool>) {
        tools.retain_mut(|tool| self.keeps(tool));
    }

    fn keeps(&mut self, tool: &mut Tool) -> bool {
        if let ToolSpec::Namespace { tools } = &mut tool.spec {
            let was_empty = tools.is_empty();
            self.tools(tools);
            return was_empty || !tools.is_empty();
        }
        let ToolSpec::Builtin {
            tool: kind, origin, ..
        } = &tool.spec
        else {
            return true;
        };
        if *kind == BuiltinTool::WebSearch {
            self.unavailable |= !can_search(tool, self.target, self.model, self.rules);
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
