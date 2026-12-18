use crate::urp::{
    ProviderProtocol, ToolChoice, ToolChoiceMode, ToolDefinition, ToolSelector, UrpRequest,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;

pub(crate) const DEEPSEEK_CHAT_TOOLS: [&str; 2] = ["deepseek_read_url", "deepseek_web_search"];

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ProtocolToolRuleSet {
    #[serde(default)]
    pub exact_types: Vec<String>,
    #[serde(default)]
    pub prefixes: Vec<String>,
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
        Self {
            responses: ProtocolToolRuleSet {
                exact_types: [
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
                ]
                .into_iter()
                .map(str::to_owned)
                .collect(),
                ..ProtocolToolRuleSet::default()
            },
            messages: ProtocolToolRuleSet {
                exact_types: [
                    "mcp_toolset",
                    "tool_search_tool_bm25",
                    "tool_search_tool_regex",
                ]
                .into_iter()
                .map(str::to_owned)
                .collect(),
                prefixes: [
                    "computer_",
                    "web_search_",
                    "web_fetch_",
                    "code_execution_",
                    "tool_search_tool_",
                    "bash_",
                    "text_editor_",
                    "memory_",
                    "advisor_",
                ]
                .into_iter()
                .map(str::to_owned)
                .collect(),
                dated_versions: true,
            },
            chat_completion: ProtocolToolRuleSet {
                exact_types: DEEPSEEK_CHAT_TOOLS.into_iter().map(str::to_owned).collect(),
                prefixes: vec!["openrouter:".to_owned()],
                ..ProtocolToolRuleSet::default()
            },
            gemini: ProtocolToolRuleSet {
                exact_types: ["web_search", "code_interpreter", "image_generation"]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                prefixes: ["web_search_", "code_execution", "web_fetch"]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                ..ProtocolToolRuleSet::default()
            },
        }
    }
}

impl ProtocolToolRuleSet {
    pub fn accepts(&self, tool_type: &str) -> bool {
        self.exact_types.iter().any(|kind| kind == tool_type)
            || self
                .prefixes
                .iter()
                .any(|prefix| tool_type.starts_with(prefix))
            || (self.dated_versions
                && tool_type.rsplit_once('_').is_some_and(|(_, suffix)| {
                    suffix.len() == 8 && suffix.bytes().all(|byte| byte.is_ascii_digit())
                }))
    }
}

impl ProtocolToolRules {
    fn native(&self, protocol: ProviderProtocol, tool_type: &str) -> bool {
        match protocol {
            ProviderProtocol::Responses => &self.responses,
            ProviderProtocol::Messages => &self.messages,
            ProviderProtocol::ChatCompletion => &self.chat_completion,
            ProviderProtocol::Gemini => &self.gemini,
            _ => return false,
        }
        .accepts(tool_type)
    }
}

fn web_search_source(tool: &ToolDefinition, rules: &ProtocolToolRules) -> Option<ProviderProtocol> {
    let kind = tool.tool_type.as_str();
    match tool.origin_protocol {
        Some(ProviderProtocol::Responses) | None
            if matches!(kind, "web_search" | "web_search_preview")
                && rules.responses.accepts(kind) =>
        {
            Some(ProviderProtocol::Responses)
        }
        Some(ProviderProtocol::Messages) | None
            if kind.starts_with("web_search_") && rules.messages.accepts(kind) =>
        {
            Some(ProviderProtocol::Messages)
        }
        _ => None,
    }
}

pub(crate) fn maps_to_chat_web_search(tool: &ToolDefinition, rules: &ProtocolToolRules) -> bool {
    web_search_source(tool, rules).is_some()
}

pub(crate) enum GeminiToolMapping {
    Search,
    CodeExecution,
    UrlContext,
    ImageOutput,
}

pub(crate) fn gemini_tool_mapping(
    tool: &ToolDefinition,
    rules: &ProtocolToolRules,
) -> Option<GeminiToolMapping> {
    let kind = tool.tool_type.as_str();
    if !rules.gemini.accepts(kind) {
        return None;
    }
    if web_search_source(tool, rules).is_some() {
        return Some(GeminiToolMapping::Search);
    }
    match (tool.origin_protocol, kind) {
        (Some(ProviderProtocol::Responses) | None, "code_interpreter")
            if rules.responses.accepts(kind) =>
        {
            Some(GeminiToolMapping::CodeExecution)
        }
        (Some(ProviderProtocol::Responses) | None, "image_generation")
            if rules.responses.accepts(kind) =>
        {
            Some(GeminiToolMapping::ImageOutput)
        }
        (Some(ProviderProtocol::Messages) | None, kind) if kind.starts_with("code_execution") => {
            Some(GeminiToolMapping::CodeExecution)
        }
        (Some(ProviderProtocol::Messages) | None, kind) if kind.starts_with("web_fetch") => {
            Some(GeminiToolMapping::UrlContext)
        }
        _ => None,
    }
}

fn supports_tool(
    tool: &ToolDefinition,
    target: ProviderProtocol,
    same_family: bool,
    rules: &ProtocolToolRules,
) -> bool {
    match tool.tool_type.as_str() {
        "function" => return true,
        "custom" => {
            return match target {
                ProviderProtocol::ChatCompletion | ProviderProtocol::Responses => {
                    tool.custom.is_some()
                }
                ProviderProtocol::Messages => tool.custom.as_ref().is_some_and(|custom| {
                    custom.extra_body.contains_key("input_schema")
                        || tool.extra_body.contains_key("input_schema")
                }),
                _ => false,
            };
        }
        _ => {}
    }
    if target == ProviderProtocol::Gemini && gemini_tool_mapping(tool, rules).is_some()
        || target == ProviderProtocol::ChatCompletion && maps_to_chat_web_search(tool, rules)
    {
        return true;
    }
    if let Some(origin) = tool.origin_protocol {
        return origin == target
            && match target {
                ProviderProtocol::ChatCompletion => rules.chat_completion.accepts(&tool.tool_type),
                ProviderProtocol::Messages
                | ProviderProtocol::Responses
                | ProviderProtocol::Gemini => true,
                _ => false,
            };
    }

    let kind = tool.tool_type.as_str();
    match target {
        ProviderProtocol::Responses | ProviderProtocol::Messages => {
            // Ambiguous, unmarked definitions have no schema provenance. Preserve unknown
            // same-family extensions, but never infer one protocol from a shared name.
            let mut matching = [
                ProviderProtocol::Responses,
                ProviderProtocol::Messages,
                ProviderProtocol::ChatCompletion,
            ]
            .into_iter()
            .filter(|&protocol| rules.native(protocol, kind));
            match matching.next() {
                Some(protocol) => protocol == target && matching.next().is_none(),
                None => same_family,
            }
        }
        _ => false,
    }
}

fn selector_matches_tool(selector: &ToolSelector, tool: &ToolDefinition) -> bool {
    if let ToolSelector::Function {
        namespace: Some(namespace),
        ..
    }
    | ToolSelector::Custom {
        namespace: Some(namespace),
        ..
    } = selector
    {
        return tool.tool_type == "namespace"
            && tool.name.as_deref() == Some(namespace.as_str())
            && tool.tools.as_ref().is_some_and(|tools| {
                tools
                    .iter()
                    .any(|tool| selector_matches_leaf(selector, tool))
            });
    }
    selector_matches_leaf(selector, tool)
}

fn selector_matches_leaf(selector: &ToolSelector, tool: &ToolDefinition) -> bool {
    match selector {
        ToolSelector::Function { name, .. } => {
            let available = match tool.tool_type.as_str() {
                "function" => tool
                    .function
                    .as_ref()
                    .map(|function| function.name.as_str()),
                // Messages' named choice addresses both functions and native tools.
                "custom" | "namespace" => None,
                _ => tool.name.as_deref(),
            };
            available == Some(name)
        }
        ToolSelector::Custom { name, .. } => tool
            .custom
            .as_ref()
            .is_some_and(|custom| custom.name == *name),
        ToolSelector::Builtin {
            tool_type,
            extra_body,
            ..
        } if tool_type == "mcp" => {
            tool.tool_type == "mcp"
                && extra_body
                    .get("server_label")
                    .and_then(Value::as_str)
                    .zip(
                        tool.config
                            .as_ref()
                            .and_then(|config| config.get("server_label"))
                            .or_else(|| tool.extra_body.get("server_label"))
                            .and_then(Value::as_str),
                    )
                    .is_some_and(|(selected, available)| selected == available)
        }
        ToolSelector::Builtin {
            tool_type, name, ..
        } => {
            tool.tool_type == *tool_type
                && name
                    .as_ref()
                    .is_none_or(|name| tool.name.as_ref() == Some(name))
        }
        ToolSelector::Raw(_) => false,
    }
}

pub(crate) fn map_web_search_tools_for_provider(
    req: &mut UrpRequest,
    target: ProviderProtocol,
    rules: &ProtocolToolRules,
) {
    let Some(tools) = req.tools.as_mut() else {
        return;
    };
    for tool in tools {
        let (kind, name) = match (tool.origin_protocol, target) {
            (Some(ProviderProtocol::Responses), ProviderProtocol::Messages)
                if web_search_source(tool, rules).is_some()
                    && rules.messages.accepts("web_search_20250305") =>
            {
                ("web_search_20250305", Some("web_search"))
            }
            (Some(ProviderProtocol::Messages), ProviderProtocol::Responses)
                if web_search_source(tool, rules).is_some()
                    && rules.responses.accepts("web_search") =>
            {
                ("web_search", None)
            }
            _ => continue,
        };
        if let Some(choice) = &mut req.tool_choice {
            for selector in choice.selectors_mut() {
                if selector_matches_tool(selector, tool) {
                    *selector = match target {
                        ProviderProtocol::Messages => {
                            ToolSelector::function("web_search".to_owned())
                        }
                        _ => ToolSelector::Builtin {
                            tool_type: kind.to_owned(),
                            name: None,
                            extra_body: HashMap::new(),
                        },
                    };
                }
            }
        }
        let mut config = tool
            .config
            .take()
            .and_then(|value| match value {
                Value::Object(config) => Some(config),
                _ => None,
            })
            .unwrap_or_default();
        let allowed_domains = match target {
            ProviderProtocol::Messages => config
                .remove("filters")
                .and_then(|mut filters| filters.as_object_mut()?.remove("allowed_domains")),
            _ => config.remove("allowed_domains"),
        };
        config.retain(|key, value| {
            if key != "user_location" {
                return false;
            }
            let Value::Object(location) = value else {
                return false;
            };
            location.retain(|key, _| {
                matches!(
                    key.as_str(),
                    "type" | "city" | "region" | "country" | "timezone"
                )
            });
            true
        });
        if let Some(domains) = allowed_domains {
            match target {
                ProviderProtocol::Messages => config.insert("allowed_domains".to_owned(), domains),
                _ => config.insert("filters".to_owned(), json!({"allowed_domains": domains})),
            };
        }
        tool.tool_type = kind.to_owned();
        tool.name = name.map(str::to_owned);
        tool.origin_protocol = Some(target);
        tool.description = None;
        tool.config = Some(Value::Object(config));
        tool.extra_body.clear();
    }
}

pub fn filter_tools_for_provider(
    req: &mut UrpRequest,
    target: ProviderProtocol,
    same_family: bool,
    rules: &ProtocolToolRules,
) {
    map_web_search_tools_for_provider(req, target, rules);
    if same_family
        && target == ProviderProtocol::Messages
        && req.tools.as_ref().is_some_and(Vec::is_empty)
    {
        return;
    }
    if same_family
        && target == ProviderProtocol::Responses
        && req.tools.as_ref().is_none_or(Vec::is_empty)
    {
        return;
    }
    let Some(tools) = req.tools.as_mut() else {
        if matches!(
            req.tool_choice,
            Some(ToolChoice::Specific { .. } | ToolChoice::AllowedTools { .. })
        ) {
            req.tool_choice = None;
        }
        return;
    };
    retain_tools(tools, target, same_family, rules);
    if tools.is_empty() {
        req.tools = None;
        req.tool_choice = None;
        return;
    }
    let available = |selector: &ToolSelector| {
        tools
            .iter()
            .any(|tool| selector_matches_tool(selector, tool))
    };
    match &mut req.tool_choice {
        Some(ToolChoice::AllowedTools { tools, .. }) => {
            if !matches!(
                target,
                ProviderProtocol::ChatCompletion
                    | ProviderProtocol::Responses
                    | ProviderProtocol::Gemini
            ) {
                req.tool_choice = None;
                return;
            }
            tools.retain(|selector| {
                (same_family && matches!(selector, ToolSelector::Raw(_))) || available(selector)
            });
            if tools.is_empty() {
                req.tool_choice = None;
            }
        }
        Some(ToolChoice::Specific { selector, .. }) if !available(selector) => {
            req.tool_choice = Some(ToolChoice::Mode(ToolChoiceMode::Auto));
        }
        _ => {}
    }
}

fn retain_tools(
    tools: &mut Vec<ToolDefinition>,
    target: ProviderProtocol,
    same_family: bool,
    rules: &ProtocolToolRules,
) {
    tools.retain_mut(|tool| {
        if !supports_tool(tool, target, same_family, rules) {
            return false;
        }
        if let Some(children) = &mut tool.tools
            && !children.is_empty()
        {
            retain_tools(children, target, same_family, rules);
            return !children.is_empty();
        }
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::urp::{decode, encode};

    #[test]
    fn gemini_native_tools_and_allowed_lists_survive_provider_filtering() {
        let mut request = decode::gemini::decode_request(&json!({"contents":[],"tools":[
            {"computerUse":{"environment":"ENVIRONMENT_BROWSER"}}, {"googleSearch":{}},
            {"functionDeclarations":[{"name":"run","parametersJsonSchema":{"type":"object"}}]}],
            "toolConfig":{"functionCallingConfig":{"mode":"VALIDATED","allowedFunctionNames":["run"]}}})).unwrap();
        let rules = ProtocolToolRules::default();
        filter_tools_for_provider(&mut request, ProviderProtocol::Gemini, false, &rules);
        assert_eq!(request.tools.as_ref().unwrap().len(), 3);
        assert!(request.tool_choice.is_some());
        assert_eq!(
            encode::gemini::encode_request(&request, "m")["toolConfig"]["functionCallingConfig"],
            json!({"mode":"VALIDATED","allowedFunctionNames":["run"]})
        );
        filter_tools_for_provider(&mut request, ProviderProtocol::Responses, true, &rules);
        assert_eq!(request.tools.as_ref().unwrap().len(), 1);
        assert_eq!(request.tools.as_ref().unwrap()[0].tool_type, "function");
    }
}
