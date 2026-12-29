use super::*;
use crate::urp::Effort;

const CODEX_BASE_INSTRUCTIONS: &str = "You are Codex, a coding agent. Follow the user's instructions and repository guidance. Inspect the workspace before editing, preserve unrelated changes, make scoped changes, and verify completed work with the tools provided by the client.";
const DEFAULT_CODEX_CONTEXT_WINDOW: i64 = 272_000;

pub(super) async fn build_models(
    state: &Gateway,
    visible_models: &[VisibleModel],
    access: model_discovery::Access,
) -> AppResult<Vec<Value>> {
    let selected: Vec<&VisibleModel> = state
        .request_config()
        .runtime
        .codex_model_ids
        .iter()
        .filter_map(|id| {
            visible_models
                .binary_search_by(|m| m.id.as_ref().cmp(id))
                .ok()
                .map(|index| &visible_models[index])
        })
        .collect();
    if selected.is_empty() {
        return Ok(Vec::new());
    }

    let profiles = model_discovery::profiles(state, selected.into_iter(), access).await?;
    Ok(profiles
        .into_iter()
        .enumerate()
        .map(|(priority, (visible, profile))| {
            codex_model_descriptor(
                &visible.id,
                priority,
                profile.reasoning_levels.as_deref().unwrap_or_default(),
                profile
                    .context_window
                    .unwrap_or(DEFAULT_CODEX_CONTEXT_WINDOW),
            )
        })
        .collect())
}

fn default_reasoning_level(efforts: &[Effort]) -> Option<&str> {
    for preferred in [Effort::Medium, Effort::High, Effort::Low] {
        if let Some(found) = efforts.iter().find(|effort| **effort == preferred) {
            return Some(found.as_str());
        }
    }
    efforts.first().map(Effort::as_str)
}

fn reasoning_effort_description(effort: &Effort) -> &str {
    match effort {
        Effort::None => "No reasoning",
        Effort::Minimal => "Fastest responses with minimal reasoning",
        Effort::Low => "Fast responses with lighter reasoning",
        Effort::Medium => "Balances speed and reasoning depth for everyday tasks",
        Effort::High => "Greater reasoning depth for complex problems",
        Effort::XHigh => "Extra high reasoning depth for complex problems",
        Effort::Max => "Maximum reasoning depth for the most complex problems",
        Effort::Other(value) => value.as_str(),
    }
}

fn codex_model_descriptor(
    model_id: &str,
    priority: usize,
    efforts: &[Effort],
    context_window: i64,
) -> Value {
    let supported_reasoning_levels: Vec<Value> = efforts
        .iter()
        .map(|effort| {
            json!({
                "effort": effort.as_str(),
                "description": reasoning_effort_description(effort),
            })
        })
        .collect();
    let supports_reasoning = !supported_reasoning_levels.is_empty();

    json!({
        "slug": model_id,
        "display_name": model_id,
        "description": "Routed by Monoize.",
        "default_reasoning_level": default_reasoning_level(efforts),
        "supported_reasoning_levels": supported_reasoning_levels,
        "shell_type": "default",
        "visibility": "list",
        "supported_in_api": true,
        "priority": priority,
        "additional_speed_tiers": [],
        "service_tiers": [],
        "default_service_tier": null,
        "availability_nux": null,
        "upgrade": null,
        "base_instructions": CODEX_BASE_INSTRUCTIONS,
        "model_messages": null,
        "include_skills_usage_instructions": false,
        "supports_reasoning_summary_parameter": supports_reasoning,
        "default_reasoning_summary": if supports_reasoning { "auto" } else { "none" },
        "support_verbosity": false,
        "default_verbosity": null,
        "apply_patch_tool_type": null,
        "web_search_tool_type": "text",
        "truncation_policy": {
            "mode": "bytes",
            "limit": 10_000
        },
        "supports_parallel_tool_calls": false,
        "supports_image_detail_original": false,
        "context_window": context_window,
        "max_context_window": context_window,
        "auto_compact_token_limit": null,
        "comp_hash": null,
        "effective_context_window_percent": 95,
        "experimental_supported_tools": [],
        "input_modalities": ["text", "image"],
        "supports_search_tool": false,
        "use_responses_lite": false,
        "auto_review_model_override": null,
        "tool_mode": null,
        "multi_agent_version": null
    })
}
