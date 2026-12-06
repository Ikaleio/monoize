//! Request `thinking` / `output_config.effort` generation and validation (RC4*).

use crate::urp::capabilities::{DisabledThinkingWire, ReasoningStyle, ResolvedModelCapabilities};
use crate::urp::encode::EncodeContext;
use crate::urp::reasoning::{budget_to_effort, effort_to_budget};
use crate::urp::{
    MESSAGES_OUTPUT_CONFIG_EXTRA_KEY, MESSAGES_THINKING_CONFIG_EXTRA_KEY, ReasoningConfig,
    ReasoningEffort, ReasoningMode, ReasoningSummaryMode,
};
use serde_json::{Map, Value, json};

/// Writes `thinking` and `output_config` for one request. Native Messages controls from the
/// client are the base; typed reasoning fields own `type`, `budget_tokens`, `display`, and
/// `effort`.
pub(super) fn encode_thinking_controls(
    obj: &mut Map<String, Value>,
    reasoning: &ReasoningConfig,
    ctx: &EncodeContext<'_>,
) {
    let caps = ctx.capabilities;
    let tiers = ctx.effective_budget_tiers();
    let adaptive = caps.reasoning_style == ReasoningStyle::AdaptiveEffort;
    let native_thinking = reasoning
        .extra_body
        .get(MESSAGES_THINKING_CONFIG_EXTRA_KEY)
        .and_then(Value::as_object);
    let native_output = reasoning
        .extra_body
        .get(MESSAGES_OUTPUT_CONFIG_EXTRA_KEY)
        .and_then(Value::as_object);
    let mut thinking = native_thinking.cloned().unwrap_or_default();
    let mut output = native_output.cloned().unwrap_or_default();
    thinking.retain(|key, _| !matches!(key.as_str(), "type" | "budget_tokens" | "display"));
    output.remove("effort");
    if output
        .get("format")
        .and_then(|v| v.get("type"))
        .and_then(Value::as_str)
        == Some("json_schema")
    {
        output.remove("format");
    }
    let explicit_thinking = native_thinking.is_some();
    let budget = reasoning.budget_tokens;
    let wants_summary = reasoning
        .summary
        .as_ref()
        .is_some_and(|summary| *summary != ReasoningSummaryMode::None);
    let mode: Option<&ReasoningMode> = if explicit_thinking {
        if reasoning.disabled() {
            Some(&ReasoningMode::Disabled)
        } else {
            reasoning.mode.as_ref()
        }
    } else if reasoning.disabled() {
        match caps.disabled_thinking_wire {
            DisabledThinkingWire::Disabled => Some(&ReasoningMode::Disabled),
            DisabledThinkingWire::BetweenTools => Some(&ReasoningMode::BetweenTools),
            DisabledThinkingWire::Omit => None,
        }
    } else if let Some(mode) = &reasoning.mode {
        Some(mode)
    } else if budget.is_none()
        && reasoning.effort.is_none()
        && native_output.is_none()
        && wants_summary
        && adaptive
    {
        // RC4c.2: a summary request needs a thinking object to carry `display`.
        Some(&ReasoningMode::Adaptive)
    } else if (budget.is_none() && reasoning.effort.is_none())
        || (native_output.is_some() && budget.is_none())
    {
        None
    } else {
        match caps.reasoning_style {
            ReasoningStyle::AdaptiveEffort => Some(&ReasoningMode::Adaptive),
            ReasoningStyle::Budget => Some(&ReasoningMode::Enabled),
            _ => None,
        }
    };
    if let Some(mode) = mode {
        thinking.insert("type".into(), json!(mode));
    }
    match budget {
        Some(budget) if explicit_thinking || mode == Some(&ReasoningMode::Enabled) => {
            thinking.insert("budget_tokens".into(), json!(budget));
        }
        None if !explicit_thinking && mode == Some(&ReasoningMode::Enabled) => {
            let budget = reasoning
                .effort
                .as_ref()
                .and_then(|effort| effort_to_budget(effort, tiers))
                .unwrap_or(tiers.medium)
                .max(1024);
            thinking.insert("budget_tokens".into(), json!(budget));
        }
        _ => {}
    }
    if let Some(display) = &reasoning.display {
        thinking.insert("display".into(), json!(display));
    } else if !explicit_thinking
        && matches!(mode, Some(ReasoningMode::Adaptive | ReasoningMode::Enabled))
        && adaptive
        && wants_summary
    {
        // Claude 5+ defaults display to "omitted"; a summary request needs it (RC4c.2).
        thinking.insert("display".into(), json!("summarized"));
    }
    if mode == Some(&ReasoningMode::Adaptive) || native_output.is_some() {
        let inferred = budget
            .filter(|_| reasoning.effort.is_none() && !explicit_thinking && native_output.is_none())
            .map(|budget| match budget_to_effort(budget, tiers) {
                ReasoningEffort::Minimal => ReasoningEffort::Low,
                ReasoningEffort::XHigh
                    if !caps.supported_efforts.contains(&ReasoningEffort::XHigh) =>
                {
                    ReasoningEffort::Max
                }
                effort => effort,
            });
        if let Some(effort) = reasoning.effort.as_ref().or(inferred.as_ref())
            && !matches!(effort, ReasoningEffort::None | ReasoningEffort::Minimal)
        {
            output.insert("effort".into(), json!(effort));
        }
    }
    if !thinking.is_empty() || native_thinking.is_some() {
        obj.insert("thinking".into(), Value::Object(thinking));
    }
    if !output.is_empty() || native_output.is_some() {
        obj.insert("output_config".into(), Value::Object(output));
    }
}

/// Rejects provider-invalid thinking controls that Monoize generated. Explicit client
/// Messages `thinking` is forwarded unvalidated (RC4d, RC4f).
pub(super) fn validate_generated_thinking_controls(
    obj: &Map<String, Value>,
    upstream_model: &str,
    caps: &ResolvedModelCapabilities,
    explicit_thinking: bool,
    explicit_output_config: bool,
) -> Result<(), String> {
    if explicit_thinking {
        return Ok(());
    }
    let Some(thinking) = obj.get("thinking").and_then(Value::as_object) else {
        return Ok(());
    };
    match thinking.get("type").and_then(Value::as_str) {
        Some("enabled") => {
            let budget = thinking
                .get("budget_tokens")
                .and_then(Value::as_u64)
                .ok_or_else(|| {
                    "Messages thinking.type=enabled requires integer budget_tokens".to_string()
                })?;
            if budget < 1024 {
                return Err("Messages thinking budget_tokens must be at least 1024".to_string());
            }
            let max_tokens = obj
                .get("max_tokens")
                .and_then(Value::as_u64)
                .ok_or_else(|| "Messages max_tokens must be a non-negative integer".to_string())?;
            if budget >= max_tokens {
                return Err(format!(
                    "Messages thinking budget_tokens ({budget}) must be less than max_tokens ({max_tokens})"
                ));
            }
            if tool_choice_forces_use(obj.get("tool_choice")) {
                return Err(
                    "Messages manual thinking is incompatible with forced tool_choice type any or tool"
                        .to_string(),
                );
            }
        }
        Some("adaptive") => {
            if tool_choice_forces_use(obj.get("tool_choice"))
                && caps.rejects_forced_tool_choice_with_adaptive
            {
                return Err(format!(
                    "Messages model {upstream_model} does not support forced tool_choice with thinking"
                ));
            }
            if !explicit_output_config
                && obj
                    .get("output_config")
                    .and_then(|config| config.get("effort"))
                    .and_then(Value::as_str)
                    == Some("xhigh")
                && !caps.supported_efforts.contains(&ReasoningEffort::XHigh)
            {
                return Err(format!(
                    "Messages model {upstream_model} does not support output_config.effort=xhigh"
                ));
            }
        }
        _ => return Ok(()),
    }

    if obj
        .get("messages")
        .and_then(Value::as_array)
        .and_then(|messages| messages.last())
        .and_then(|message| message.get("role"))
        .and_then(Value::as_str)
        == Some("assistant")
    {
        return Err("Messages thinking is incompatible with assistant prefill".to_string());
    }
    Ok(())
}

fn tool_choice_forces_use(tool_choice: Option<&Value>) -> bool {
    match tool_choice {
        Some(Value::Object(choice)) => matches!(
            choice.get("type").and_then(Value::as_str),
            Some("any" | "tool")
        ),
        Some(Value::String(choice)) => matches!(choice.as_str(), "any" | "required" | "tool"),
        _ => false,
    }
}
