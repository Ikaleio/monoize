use crate::urp::capabilities::{DisabledThinkingWire, ReasoningStyle, ResolvedModelCapabilities};
use crate::urp::media::MediaError;
use crate::urp::reasoning::{ReasoningBudgetTiers, budget_to_effort};
use crate::urp::{
    Node, ProviderProtocol, ReasoningDisplay, ReasoningMode, ReasoningSummaryMode, UrpRequest,
};
use serde_json::{Value, json};

/// Check before cross-protocol shaping removes provider-specific items.
pub(crate) fn requires_responses_input(node: &Node) -> bool {
    let Node::ProviderItem {
        origin_protocol: ProviderProtocol::Responses,
        item_type,
        body,
        ..
    } = node
    else {
        return false;
    };
    match item_type.as_str() {
        "input_video_reference"
        | "video_metadata_call"
        | "video_metadata_call_output"
        | "video_read_call"
        | "video_read_call_output"
        | "reasoning_deadline"
        | "current_time_reminder"
        | "clock_call"
        | "clock_call_output" => true,
        "configuration_update" => body.pointer("/reasoning/experimental/persistent").is_some(),
        _ => false,
    }
}

/// Validate the effective controls after request transforms and tool filtering.
pub(crate) fn validate_responses_controls(
    req: &UrpRequest,
    target: ProviderProtocol,
) -> Result<(), MediaError> {
    if let Some(reasoning) = &req.reasoning
        && let Some(persistent) = reasoning.persistent()
    {
        if target != ProviderProtocol::Responses {
            return Err(MediaError::capability(
                "Persistent reasoning requires a Responses upstream.",
            ));
        }
        if persistent.deadline != "24h" {
            return Err("reasoning.experimental.persistent.deadline must be 24h".into());
        }
        if reasoning.effort.is_some() || reasoning.disabled() {
            return Err("Omit reasoning.effort when using persistent reasoning.".into());
        }
        if !req
            .tools
            .iter()
            .flatten()
            .any(|tool| tool.tool_type == "clock")
        {
            return Err("Persistent reasoning requires the clock tool.".into());
        }
    }
    Ok(())
}

pub(crate) fn thinking_active(req: &UrpRequest, caps: &ResolvedModelCapabilities) -> bool {
    let style = caps.reasoning_style;
    if style == ReasoningStyle::Unsupported {
        return false;
    }
    if caps.disabled_thinking_wire == DisabledThinkingWire::Omit
        || (style == ReasoningStyle::Budget && !caps.budget_can_disable)
    {
        return true;
    }
    let Some(reasoning) = req
        .reasoning
        .as_ref()
        .filter(|reasoning| !reasoning.disabled())
    else {
        return false;
    };
    matches!(
        reasoning.mode,
        Some(ReasoningMode::Enabled | ReasoningMode::Adaptive | ReasoningMode::BetweenTools)
    ) || reasoning.effort.is_some()
        || reasoning.persistent().is_some()
        || reasoning.budget_tokens.is_some_and(|budget| budget > 0)
        || (style == ReasoningStyle::AdaptiveEffort
            && reasoning
                .summary
                .as_ref()
                .is_some_and(|summary| *summary != ReasoningSummaryMode::None))
}

pub fn apply_sampling_constraints(
    req: &mut UrpRequest,
    caps: &ResolvedModelCapabilities,
    same_family: bool,
    thinking_active: bool,
) {
    if same_family {
        return;
    }
    let sampling = &caps.sampling;
    if sampling.allow_temperature == Some(false)
        || (thinking_active
            && sampling.thinking_temperature.is_some_and(|expected| {
                req.temperature
                    .or_else(|| req.extra_body.get("temperature").and_then(Value::as_f64))
                    .is_some_and(|value| value != expected)
            }))
    {
        req.temperature = None;
        req.extra_body.remove("temperature");
    }
    if sampling.allow_top_p == Some(false)
        || (thinking_active
            && (sampling.thinking_top_p_min.is_some() || sampling.thinking_top_p_max.is_some())
            && req
                .top_p
                .or_else(|| req.extra_body.get("top_p").and_then(Value::as_f64))
                .is_some_and(|value| {
                    sampling.thinking_top_p_min.is_some_and(|min| value < min)
                        || sampling.thinking_top_p_max.is_some_and(|max| value > max)
                }))
    {
        req.top_p = None;
        req.extra_body.remove("top_p");
    }
    if sampling.allow_top_k == Some(false)
        || (thinking_active && sampling.thinking_allow_top_k == Some(false))
    {
        if let Some(config) = &mut req.sampling {
            config.top_k = None;
        }
        req.extra_body.remove("top_k");
    }
}

/// Controls for chat-shaped clients replaying statelessly through Responses.
pub fn apply_cross_family_responses_controls(req: &mut UrpRequest, tiers: &ReasoningBudgetTiers) {
    req.extra_body.remove("previous_response_id");
    req.extra_body.remove("conversation");
    req.extra_body
        .entry("include".to_string())
        .or_insert_with(|| json!(["reasoning.encrypted_content"]));
    req.extra_body
        .insert("store".to_string(), Value::Bool(false));
    let Some(reasoning) = req.reasoning.as_mut() else {
        return;
    };
    if !matches!(
        reasoning.mode,
        Some(ReasoningMode::Enabled | ReasoningMode::Adaptive)
    ) {
        return;
    }
    if reasoning.persistent().is_none()
        && reasoning.effort.is_none()
        && let Some(budget) = reasoning.budget_tokens
    {
        reasoning.effort = Some(budget_to_effort(budget, tiers));
    }
    if reasoning.summary.is_none() && reasoning.display != Some(ReasoningDisplay::Omitted) {
        reasoning.summary = Some(ReasoningSummaryMode::Auto);
    }
}
