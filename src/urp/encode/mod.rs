pub mod anthropic;
pub mod gemini;
pub mod openai_chat;
pub mod openai_image;
pub mod openai_responses;
pub mod openrouter_image;
pub mod replicate;

use crate::urp::capabilities::{CapabilityCatalog, ResolvedModelCapabilities};
use crate::urp::compat::ProtocolToolRules;
use crate::urp::decode::remove_untrusted_internal_keys;
use crate::urp::reasoning::ReasoningBudgetTiers;
use crate::urp::{
    InputDetails, Node, OrdinaryRole, OutputDetails, ProviderProtocol, ToolChoice, Usage,
    is_internal_key,
};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::LazyLock;

pub struct EncodeContext<'a> {
    pub capabilities: &'a ResolvedModelCapabilities,
    pub same_family: bool,
    pub budget_tiers: &'a ReasoningBudgetTiers,
    pub tool_rules: &'a ProtocolToolRules,
}

impl EncodeContext<'_> {
    pub(crate) fn effective_budget_tiers(&self) -> &ReasoningBudgetTiers {
        self.capabilities
            .effort_budgets
            .as_ref()
            .unwrap_or(self.budget_tiers)
    }
}

pub(crate) fn with_builtin_context<R>(
    protocol: ProviderProtocol,
    dialect: Option<openai_chat::ChatDialect>,
    upstream_model: &str,
    encode: impl FnOnce(&EncodeContext<'_>) -> R,
) -> R {
    static CATALOG: LazyLock<CapabilityCatalog> = LazyLock::new(CapabilityCatalog::builtin);
    static BUDGET_TIERS: LazyLock<ReasoningBudgetTiers> =
        LazyLock::new(ReasoningBudgetTiers::default);
    static TOOL_RULES: LazyLock<ProtocolToolRules> = LazyLock::new(ProtocolToolRules::default);

    let resolution = CATALOG.resolve(protocol, dialect, upstream_model, None);
    let ctx = EncodeContext {
        capabilities: &resolution.capabilities,
        same_family: true,
        budget_tiers: &BUDGET_TIERS,
        tool_rules: &TOOL_RULES,
    };
    encode(&ctx)
}

pub fn merge_extra(obj: &mut Map<String, Value>, extra: &HashMap<String, Value>) {
    for (k, v) in extra {
        if !is_internal_key(k) && !obj.contains_key(k) {
            obj.insert(k.clone(), v.clone());
        }
    }
}

/// Returns a wire-only clone of an opaque ProviderItem body with internal adapter keys removed.
pub(crate) fn sanitize_provider_item_wire_body(body: &Value) -> Value {
    let mut sanitized = body.clone();
    remove_untrusted_internal_keys(&mut sanitized);
    sanitized
}

fn encode_openai_tool_choice(tc: &ToolChoice, nested: bool) -> Value {
    let mut value = tc.to_value(Some(nested));
    remove_untrusted_internal_keys(&mut value);
    if let Value::Object(obj) = &mut value {
        obj.remove("disable_parallel_tool_use");
        if let Some(mode @ ("auto" | "required" | "none")) = obj.get("type").and_then(Value::as_str)
        {
            return Value::String(mode.to_owned());
        }
    }
    value
}

pub fn tool_choice_to_chat_value(tc: &ToolChoice) -> Value {
    encode_openai_tool_choice(tc, true)
}

pub fn tool_choice_to_responses_value(tc: &ToolChoice) -> Value {
    encode_openai_tool_choice(tc, false)
}

pub fn usage_input_details(usage: &Usage) -> InputDetails {
    usage.input_details.clone().unwrap_or_default()
}

pub fn usage_output_details(usage: &Usage) -> OutputDetails {
    usage.output_details.clone().unwrap_or_default()
}

pub fn ordinary_role_to_str(role: OrdinaryRole) -> &'static str {
    match role {
        OrdinaryRole::System => "system",
        OrdinaryRole::Developer => "developer",
        OrdinaryRole::User => "user",
        OrdinaryRole::Assistant => "assistant",
    }
}

pub fn text_from_nodes(nodes: &[Node]) -> String {
    let mut out = String::new();
    for n in nodes {
        if let Node::Text { content, .. } = n {
            out.push_str(content);
        }
    }
    out
}
