use super::*;
use crate::model_registry_store::ModelTokenLimits;
use crate::monoize_routing::{MonoizeChannel, MonoizeProvider};
use crate::urp::{
    Effort, Protocol,
    capabilities::{COMMON_REASONING_EFFORTS, ReasoningStyle, ResolvedModelCapabilities},
};
use std::collections::HashSet;

const CODEX_BASE_INSTRUCTIONS: &str = "You are Codex, a coding agent. Follow the user's instructions and repository guidance. Inspect the workspace before editing, preserve unrelated changes, make scoped changes, and verify completed work with the tools provided by the client.";
const DEFAULT_CODEX_CONTEXT_WINDOW: i64 = 272_000;

pub(super) struct CodexDiscoveryContext {
    pub effective_groups: Option<Vec<String>>,
    pub max_multiplier: Option<Multiplier>,
}

pub(super) async fn build_models(
    state: &AppState,
    visible_models: &[VisibleModel],
    ctx: CodexDiscoveryContext,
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

    let routing_catalog = request_catalog(state).await?;
    let capability_catalog = state
        .request_config()
        .capabilities
        .get_or_try_init(|| state.model_capability_store.catalog())
        .await
        .map_err(|err| {
            AppError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "capability_store_error",
                err,
            )
        })?;
    let group_ratios = if ctx.max_multiplier.is_some() {
        Some(
            state
                .request_config()
                .group_ratios
                .get_or_try_init(|| state.group_billing_ratios())
                .await
                .map_err(|e| {
                    AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e)
                })?,
        )
    } else {
        None
    };
    let effective_groups =
        filter_effective_groups_by_max_multiplier(state, &ctx.effective_groups, ctx.max_multiplier)
            .await?;

    let mut resolved = Vec::with_capacity(selected.len());
    let mut metadata_keys: Vec<String> = Vec::with_capacity(selected.len());
    let mut seen_keys: HashSet<String> = HashSet::with_capacity(selected.len());

    for visible in selected {
        let target = visible.target.as_ref();
        let providers = routing_catalog.providers_for_model(target);
        let primary = select_primary_channel(
            &providers,
            target,
            &effective_groups,
            ctx.max_multiplier,
            group_ratios.map(Arc::as_ref),
        );
        let (upstream_model, efforts) = match primary {
            Some((channel, protocol, chat_dialect)) => {
                let upstream_model = channel
                    .models
                    .get(target)
                    .map(|entry| resolve_upstream_model(target, entry))
                    .unwrap_or_else(|| target.to_owned());
                let patch = channel.model_capability_patch(target);
                let caps = capability_catalog
                    .resolve(protocol, chat_dialect, &upstream_model, patch.as_ref())
                    .capabilities;
                let efforts = resolved_codex_efforts(&caps);
                (Some(upstream_model), efforts)
            }
            None => (None, Vec::new()),
        };

        if seen_keys.insert(target.to_owned()) {
            metadata_keys.push(target.to_owned());
        }
        if let Some(upstream) = upstream_model.as_deref()
            && seen_keys.insert(upstream.to_owned())
        {
            metadata_keys.push(upstream.to_owned());
        }
        resolved.push((visible, upstream_model, efforts));
    }

    let limits = state
        .model_registry_store
        .model_token_limits(metadata_keys.iter().map(String::as_str))
        .await
        .map_err(|err| {
            AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "model_store_error", err)
        })?;

    Ok(resolved
        .into_iter()
        .enumerate()
        .map(|(priority, (visible, upstream_model, efforts))| {
            let metadata = limits.get(visible.target.as_ref()).or_else(|| {
                upstream_model
                    .as_deref()
                    .and_then(|upstream| limits.get(upstream))
            });
            codex_model_descriptor(visible.id.as_ref(), priority, &efforts, metadata)
        })
        .collect())
}

fn provider_eligible(
    provider: &MonoizeProvider,
    effective_groups: &Option<Vec<String>>,
    max_multiplier: Option<Multiplier>,
    group_ratios: Option<&HashMap<String, String>>,
) -> bool {
    if !provider.enabled
        || !crate::users::is_provider_group_eligible(&provider.group_ids, effective_groups)
    {
        return false;
    }
    if effective_groups.is_some() {
        return true;
    }
    let Some(max) = max_multiplier else {
        return true;
    };
    let Some(ratios) = group_ratios else {
        return true;
    };
    provider.group_ids.iter().any(|group_id| {
        ratios
            .get(group_id.as_str())
            .and_then(|raw| Multiplier::parse(raw).ok())
            .unwrap_or(Multiplier::ONE)
            <= max
    })
}

/// A channel with the protocol and the vendor that it uses for a model.
type Upstream<'a> = (
    &'a MonoizeChannel,
    Option<Protocol>,
    Option<urp::ChatDialect>,
);

/// Deterministically picks the primary eligible generation channel for `target`,
/// matching routing's group rank and provider priority order, then highest channel weight.
fn select_primary_channel<'a>(
    providers: &'a [MonoizeProvider],
    target: &str,
    effective_groups: &Option<Vec<String>>,
    max_multiplier: Option<Multiplier>,
    group_ratios: Option<&HashMap<String, String>>,
) -> Option<Upstream<'a>> {
    // With the rank and the position of its provider.
    let mut best: Option<(usize, usize, Upstream<'a>)> = None;

    for (provider_index, provider) in providers.iter().enumerate() {
        if !provider_eligible(provider, effective_groups, max_multiplier, group_ratios) {
            continue;
        }
        let rank = crate::users::provider_group_rank(&provider.group_ids, effective_groups);
        if best.is_some_and(|(best_rank, best_idx, ..)| {
            (rank, provider_index) >= (best_rank, best_idx)
        }) {
            continue;
        }
        let mut best_channel: Option<(i32, Upstream<'a>)> = None;
        for channel in &provider.channels {
            if !channel.models.contains_key(target) {
                continue;
            }
            let (provider_type, chat_dialect, _) = channel.effective_api_type(target);
            if provider_type.decision_format().is_some() {
                continue;
            }
            let protocol = provider_type.wire();
            if best_channel.is_none_or(|(best_weight, ..)| channel.weight > best_weight) {
                best_channel = Some((channel.weight, (channel, protocol, chat_dialect)));
            }
        }
        if let Some((_, upstream)) = best_channel {
            best = Some((rank, provider_index, upstream));
        }
    }

    best.map(|(.., upstream)| upstream)
}

fn resolved_codex_efforts(caps: &ResolvedModelCapabilities) -> Vec<Effort> {
    let raw: &[Effort] = match caps.reasoning_style {
        ReasoningStyle::Unsupported => &[],
        ReasoningStyle::Budget if caps.supported_efforts.is_empty() => COMMON_REASONING_EFFORTS,
        ReasoningStyle::Effort | ReasoningStyle::AdaptiveEffort | ReasoningStyle::Budget => {
            &caps.supported_efforts
        }
    };
    let mut efforts = Vec::with_capacity(raw.len());
    for effort in raw {
        if !efforts.contains(effort) {
            efforts.push(effort.clone());
        }
    }
    efforts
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
    metadata: Option<&ModelTokenLimits>,
) -> Value {
    let context_window = metadata
        .and_then(|m| m.max_tokens.or(m.max_input_tokens))
        .filter(|&limit| limit > 0)
        .unwrap_or(DEFAULT_CODEX_CONTEXT_WINDOW);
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
