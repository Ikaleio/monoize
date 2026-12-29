use super::*;
use crate::urp::Effort;

// Required by ModelsResponse even for models with no model-specific instruction template.
const CODEX_BASE_INSTRUCTIONS: &str = "You are Codex, a coding agent. Follow the user's instructions and repository guidance. Inspect the workspace before editing, preserve unrelated changes, make scoped changes, and verify completed work with the tools provided by the client.";

/// Combines the installed CLI's offline catalog with the models that this key can use.
/// A provider catalog replaces whole entries, including the model's own instructions.
pub fn codex_catalog(mut bundled: Value, models: &[(String, ModelProfile)]) -> Option<Value> {
    let entries = bundled.get_mut("models")?.as_array_mut()?;
    if entries.is_empty() {
        return None;
    }
    let mut native = HashMap::with_capacity(entries.len());
    for entry in entries.drain(..) {
        let slug = entry.get("slug")?.as_str()?;
        if slug.is_empty() || native.insert(slug.to_owned(), (entry, 0usize)).is_some() {
            return None;
        }
    }
    // The instructions can be sizable. Only aliases of the same upstream require a copy.
    for (_, profile) in models {
        if profile.protocol == Some(ProviderType::Responses)
            && let Some((_, remaining)) = native.get_mut(&profile.canonical)
        {
            *remaining += 1;
        }
    }
    let mut result = Vec::with_capacity(models.len());
    for (id, profile) in models.iter().filter(|(_, profile)| conversation(profile)) {
        let known = (profile.protocol == Some(ProviderType::Responses))
            .then(|| native.get_mut(&profile.canonical))
            .flatten();
        let entry = match known {
            Some((entry, remaining)) => {
                *remaining -= 1;
                let entry = if *remaining == 0 {
                    entry.take()
                } else {
                    entry.clone()
                };
                native_model(entry, id, profile)
            }
            None => codex_model_descriptor(id, result.len(), profile),
        };
        result.push(entry);
    }
    if result.is_empty() {
        return None;
    }
    let mut output = Map::new();
    output.insert("models".to_owned(), Value::Array(result));
    Some(Value::Object(output))
}

fn conversation(profile: &ModelProfile) -> bool {
    profile.protocol.is_some() && !profile.image_only
}

fn native_model(mut model: Value, id: &str, profile: &ModelProfile) -> Value {
    if model["slug"] != id {
        model["slug"] = id.into();
        model["display_name"] = id.into();
    }
    // Responses Lite selects the private standalone search service, not hosted web search.
    if model["use_responses_lite"] == true {
        model["use_responses_lite"] = false.into();
    }
    if profile.tool_search == Some(false) && model["supports_search_tool"] == true {
        model["supports_search_tool"] = false.into();
    }
    if profile.priority == Some(false) {
        if let Some(tiers) = model.get_mut("service_tiers").and_then(Value::as_array_mut) {
            tiers.retain(|tier| tier["id"] != "priority");
        }
        if let Some(speeds) = model
            .get_mut("additional_speed_tiers")
            .and_then(Value::as_array_mut)
        {
            speeds.retain(|speed| speed != "fast");
        }
        if model["default_service_tier"] == "priority" {
            model
                .as_object_mut()
                .unwrap()
                .shift_remove("default_service_tier");
        }
    }
    if profile.restrict_efforts {
        let efforts = profile.reasoning_levels.as_deref().unwrap_or_default();
        let accepted = |value: &Value| efforts.iter().any(|level| value == level.as_str());
        if let Some(levels) = model["supported_reasoning_levels"].as_array_mut() {
            levels.retain(|level| accepted(&level["effort"]));
        }
        for field in ["default_reasoning_level", "multi_agent_reasoning_effort"] {
            if !model[field].is_null() && !accepted(&model[field]) {
                model[field] = model["supported_reasoning_levels"][0]["effort"].clone();
            }
        }
        if efforts.is_empty() {
            model["supports_reasoning_summary_parameter"] = false.into();
            model["default_reasoning_summary"] = "none".into();
        }
    }
    if let Some(limit) = profile.context_window {
        for field in ["context_window", "max_context_window"] {
            if model[field].as_i64().is_some_and(|n| n > limit) {
                model[field] = limit.into();
            }
        }
    }
    if let Some(window) = model["context_window"].as_i64()
        && model["auto_compact_token_limit"]
            .as_i64()
            .is_some_and(|n| n > window)
    {
        model["auto_compact_token_limit"] = window.into();
    }
    model
}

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

    let profiles = model_discovery::profiles(state, selected.into_iter(), access, true).await?;
    Ok(profiles
        .into_iter()
        .filter(|(_, profile)| conversation(profile))
        .enumerate()
        .map(|(priority, (visible, mut profile))| {
            // Preserve the server's historical picker fallback, not a model limit in Lite.
            profile.context_window.get_or_insert(272_000);
            codex_model_descriptor(&visible.id, priority, &profile)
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

fn codex_model_descriptor(model_id: &str, priority: usize, profile: &ModelProfile) -> Value {
    let efforts = profile.reasoning_levels.as_deref().unwrap_or_default();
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

    let mut tiers = Vec::new();
    if profile.priority == Some(true) {
        tiers.push(json!({
            "id": "priority", "name": "Fast", "description": "Priority processing at a higher cost"
        }));
    }
    let mut modalities = vec!["text"];
    if profile.image_input == Some(true) {
        modalities.push("image");
    }
    let native = profile.protocol == Some(ProviderType::Responses);
    let mut descriptor = json!({
        "slug": model_id,
        "display_name": model_id,
        "description": "Routed by Monoize.",
        "base_instructions": CODEX_BASE_INSTRUCTIONS,
        "default_reasoning_level": default_reasoning_level(efforts),
        "supported_reasoning_levels": supported_reasoning_levels,
        "shell_type": "default",
        "visibility": "list",
        "supported_in_api": true,
        "priority": priority,
        "service_tiers": tiers,
        "supports_reasoning_summary_parameter": supports_reasoning,
        "default_reasoning_summary": if supports_reasoning { "auto" } else { "none" },
        "support_verbosity": profile.verbosity,
        "apply_patch_tool_type": "freeform",
        "web_search_tool_type": if native && profile.original_detail { "text_and_image" } else { "text" },
        "truncation_policy": {
            "mode": "bytes",
            "limit": 10_000
        },
        "supports_image_detail_original": profile.original_detail,
        "experimental_supported_tools": [],
        "input_modalities": modalities,
        "supports_search_tool": profile.tool_search == Some(true)
    });
    if let Some(window) = profile.context_band() {
        descriptor["context_window"] = window.into();
        descriptor["max_context_window"] = profile.context_window.into();
        if let Some(limit) = profile.input_limit.filter(|&n| n < window) {
            descriptor["auto_compact_token_limit"] = limit.into();
        }
    }
    descriptor
}
