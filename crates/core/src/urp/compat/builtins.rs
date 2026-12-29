//! Which provider tools an operator lets through, by their native type names.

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

/// Removes the provider tools that do not reach the target, and what the choice says about them.
pub(super) fn filter(
    request: &mut Request,
    target: Protocol,
    rules: &ProtocolToolRules,
    losses: &mut Losses,
) {
    let mut filter = Filter {
        target,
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
    let gone = filter.gone;
    if gone.is_empty() {
        return;
    }
    for kind in &gone {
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
    target: Protocol,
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
        let keeps = self.rules.let_through(tool, kind, *origin, self.target);
        if !keeps {
            self.gone.push(kind.clone());
        }
        keeps
    }
}
