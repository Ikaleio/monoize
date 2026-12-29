use crate::media::{MediaPolicy, ScopedMediaOverride, ScopedMediaRule};
use crate::transforms::{Phase, TransformRuleConfig, canonicalize_transform_rules};
use crate::urp::{
    capabilities::{CapabilityPatch, ReasoningStyle, ScopedCapabilityOverride, SystemRoleWire},
    compat::wire::{
        DownstreamChatReasoningWire, DownstreamWireFlatOptions, DownstreamWireOptions,
        ScopedDownstreamWireOverride,
    },
    reasoning::ReasoningBudgetTiers,
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use std::collections::BTreeMap;

pub fn lower_legacy_transform_rules(
    transforms: &mut Vec<TransformRuleConfig>,
    media: &mut MediaPolicy,
    wire: &mut DownstreamWireOptions,
    caps: &mut Vec<ScopedCapabilityOverride>,
) -> Result<bool, String> {
    let changed = canonicalize_transform_rules(transforms);
    let mut unpaired = Vec::new();
    let mut retained = 0;
    for index in 0..transforms.len() {
        let rule = &mut transforms[index];
        if lower_media(rule, media)?
            || lower_wire(rule, wire)?
            || lower_capability(rule, caps, &mut unpaired)?
        {
            continue;
        }
        if index != retained {
            transforms.swap(index, retained);
        }
        retained += 1;
    }
    let removed = retained != transforms.len();
    transforms.truncate(retained);
    Ok(changed || removed)
}

/// PATCH must distinguish omitted policy groups from an explicit empty object or array.
pub fn lower_legacy_update(
    transforms: &mut Option<Vec<TransformRuleConfig>>,
    media: &mut Option<MediaPolicy>,
    wire: &mut Option<DownstreamWireOptions>,
    caps: &mut Option<Vec<ScopedCapabilityOverride>>,
) -> Result<(), String> {
    let Some(rules) = transforms else {
        return Ok(());
    };
    let mut promoted_media = MediaPolicy::default();
    let mut promoted_wire = DownstreamWireOptions::default();
    let mut promoted_caps = Vec::new();
    lower_legacy_transform_rules(
        rules,
        media.as_mut().unwrap_or(&mut promoted_media),
        wire.as_mut().unwrap_or(&mut promoted_wire),
        caps.as_mut().unwrap_or(&mut promoted_caps),
    )?;
    if !promoted_media.is_empty() {
        *media = Some(promoted_media);
    }
    if !promoted_wire.is_empty() {
        *wire = Some(promoted_wire);
    }
    if !promoted_caps.is_empty() {
        *caps = Some(promoted_caps);
    }
    Ok(())
}

fn config<T: DeserializeOwned>(rule: &mut TransformRuleConfig) -> Result<T, String> {
    let raw = match rule.config.take() {
        Value::Null => Value::Object(Default::default()),
        value => value,
    };
    serde_json::from_value(raw).map_err(|e| format!("invalid {} config: {e}", rule.transform))
}

fn field<T: DeserializeOwned>(
    rule: &mut TransformRuleConfig,
    key: &str,
) -> Result<Option<T>, String> {
    let Some(raw) = rule.config.get_mut(key) else {
        return Ok(None);
    };
    serde_json::from_value(raw.take()).map_err(|e| format!("invalid {}.{key}: {e}", rule.transform))
}

fn put_media<T: DeserializeOwned>(
    rule: &mut TransformRuleConfig,
    slot: &mut Option<ScopedMediaRule<T>>,
    has_prior_override: bool,
    scoped: &mut Option<T>,
) -> Result<bool, String> {
    let config = config(rule)?;
    if slot.is_none() && !has_prior_override && rule.models.is_none() {
        *slot = Some(ScopedMediaRule {
            enabled: rule.enabled,
            models: None,
            config,
        });
        Ok(false)
    } else {
        *scoped = Some(config);
        Ok(true)
    }
}

fn override_models(rule: &mut TransformRuleConfig) -> Vec<String> {
    rule.models.take().unwrap_or_else(|| vec!["*".to_owned()])
}

fn lower_media(rule: &mut TransformRuleConfig, media: &mut MediaPolicy) -> Result<bool, String> {
    let mut entry = ScopedMediaOverride {
        enabled: rule.enabled,
        models: Vec::new(),
        compress_input: None,
        compress_output: None,
        resolve_input_urls: None,
        resolve_output_urls: None,
    };
    let scoped = match rule.transform.as_str() {
        "image_compress_input" => {
            if rule.phase != Phase::Request {
                return Ok(true);
            }
            let prior = media
                .model_overrides
                .iter()
                .any(|o| o.compress_input.is_some());
            put_media(
                rule,
                &mut media.compress_input,
                prior,
                &mut entry.compress_input,
            )?
        }
        "image_compress_output" => {
            if rule.phase != Phase::Response {
                return Ok(true);
            }
            let prior = media
                .model_overrides
                .iter()
                .any(|o| o.compress_output.is_some());
            put_media(
                rule,
                &mut media.compress_output,
                prior,
                &mut entry.compress_output,
            )?
        }
        "image_resolve_urls" if rule.phase == Phase::Request => {
            let prior = media
                .model_overrides
                .iter()
                .any(|o| o.resolve_input_urls.is_some());
            put_media(
                rule,
                &mut media.resolve_input_urls,
                prior,
                &mut entry.resolve_input_urls,
            )?
        }
        "image_resolve_urls" => {
            let prior = media
                .model_overrides
                .iter()
                .any(|o| o.resolve_output_urls.is_some());
            put_media(
                rule,
                &mut media.resolve_output_urls,
                prior,
                &mut entry.resolve_output_urls,
            )?
        }
        _ => return Ok(false),
    };
    if scoped {
        entry.models = override_models(rule);
        media.model_overrides.push(entry);
    }
    Ok(true)
}

fn think_tag(rule: &mut TransformRuleConfig) -> Result<String, String> {
    let tag: String = field(rule, "tag")?.unwrap_or_else(|| "think".to_owned());
    if tag.trim().is_empty() {
        return Err(format!("{}.tag must be non-empty", rule.transform));
    }
    Ok(tag)
}

fn lower_wire(
    rule: &mut TransformRuleConfig,
    wire: &mut DownstreamWireOptions,
) -> Result<bool, String> {
    use DownstreamChatReasoningWire::{ReasoningContent, SummaryOnly, ThinkXml};
    let is_wire = matches!(
        rule.transform.as_str(),
        "stream_split_sse_frames"
            | "reasoning_strip_encrypted"
            | "reasoning_inject_content_field"
            | "reasoning_summary_to_raw_cot"
            | "reasoning_to_think_xml"
            | "reasoning_content_to_summary"
            | "image_output_to_markdown"
    );
    if !is_wire {
        return Ok(false);
    }
    if rule.phase != Phase::Response {
        return Ok(true);
    }
    let mut options = DownstreamWireFlatOptions::default();
    let occupied = match rule.transform.as_str() {
        "stream_split_sse_frames" => {
            let length = field(rule, "max_frame_length")?.unwrap_or(131_072);
            if length == 0 {
                return Err("stream_split_sse_frames.max_frame_length must be >= 1".into());
            }
            options.sse_max_frame_length = Some(length);
            wire.sse_max_frame_length.is_some()
                || wire
                    .model_overrides
                    .iter()
                    .any(|o| o.options.sse_max_frame_length.is_some())
        }
        "reasoning_strip_encrypted" => {
            options.strip_encrypted_reasoning = Some(true);
            wire.strip_encrypted_reasoning.is_some()
                || wire
                    .model_overrides
                    .iter()
                    .any(|o| o.options.strip_encrypted_reasoning.is_some())
        }
        "reasoning_inject_content_field" => {
            options.chat_reasoning_wire = Some(ReasoningContent);
            wire.chat_reasoning_wire.is_some()
                || wire
                    .model_overrides
                    .iter()
                    .any(|o| o.options.chat_reasoning_wire.is_some())
        }
        "reasoning_summary_to_raw_cot" => {
            options.chat_reasoning_wire = Some(SummaryOnly);
            wire.chat_reasoning_wire.is_some()
                || wire
                    .model_overrides
                    .iter()
                    .any(|o| o.options.chat_reasoning_wire.is_some())
        }
        "reasoning_to_think_xml" => {
            options.chat_reasoning_wire = Some(ThinkXml);
            options.chat_think_xml_tag = Some(think_tag(rule)?);
            wire.chat_reasoning_wire.is_some()
                || wire.chat_think_xml_tag.is_some()
                || wire.model_overrides.iter().any(|o| {
                    o.options.chat_reasoning_wire.is_some()
                        || o.options.chat_think_xml_tag.is_some()
                })
        }
        "reasoning_content_to_summary" => {
            options.responses_content_to_summary = Some(true);
            wire.responses_content_to_summary.is_some()
                || wire
                    .model_overrides
                    .iter()
                    .any(|o| o.options.responses_content_to_summary.is_some())
        }
        "image_output_to_markdown" => {
            let template: Option<String> = field(rule, "template")?;
            if template.as_deref().is_some_and(str::is_empty) {
                return Err("image_output_to_markdown.template must be non-empty".into());
            }
            options.assistant_images_to_markdown = Some(true);
            options.assistant_image_markdown_template = template;
            wire.assistant_images_to_markdown.is_some()
                || wire.assistant_image_markdown_template.is_some()
                || wire.model_overrides.iter().any(|o| {
                    o.options.assistant_images_to_markdown.is_some()
                        || o.options.assistant_image_markdown_template.is_some()
                })
        }
        _ => unreachable!(),
    };
    let scoped = rule.models.is_some();
    if scoped || occupied || !rule.enabled {
        wire.model_overrides.push(ScopedDownstreamWireOverride {
            enabled: rule.enabled,
            models: override_models(rule),
            options,
        });
    } else {
        wire.merge_flat(options);
    }
    Ok(true)
}

fn budget_tiers(rule: &mut TransformRuleConfig) -> Result<ReasoningBudgetTiers, String> {
    #[derive(Deserialize)]
    struct Budget {
        low: u64,
        med: u64,
        high: u64,
        xhigh: Option<u64>,
        max: Option<u64>,
    }
    let budget: Budget = config(rule)?;
    let xhigh = budget.xhigh.unwrap_or(budget.high);
    Ok(ReasoningBudgetTiers {
        minimal: budget.low,
        low: budget.low,
        medium: budget.med,
        high: budget.high,
        xhigh,
        max: budget.max.unwrap_or(xhigh),
    })
}

fn expected_capability_phase(id: &str) -> Option<Option<Phase>> {
    match id {
        "reasoning_effort_to_budget"
        | "reasoning_effort_to_model_suffix"
        | "role_developer_to_system"
        | "role_system_to_developer"
        | "role_merge_consecutive"
        | "prompt_append_empty_user"
        | "prompt_strip_orphaned_tool_calls"
        | "stream_force" => Some(Some(Phase::Request)),
        "reasoning_from_think_xml" | "image_markdown_to_output" => Some(Some(Phase::Response)),
        "field_custom_tools_to_function" | "field_alias_reserved_tool_names" => Some(None),
        _ => None,
    }
}

fn lower_capability(
    rule: &mut TransformRuleConfig,
    caps: &mut Vec<ScopedCapabilityOverride>,
    unpaired: &mut Vec<(Phase, usize)>,
) -> Result<bool, String> {
    let Some(required_phase) = expected_capability_phase(rule.transform.as_str()) else {
        return Ok(false);
    };
    if required_phase.is_some_and(|expected| rule.phase != expected) {
        return Ok(true);
    }
    let mut patch = CapabilityPatch::default();
    match rule.transform.as_str() {
        "reasoning_effort_to_budget" => {
            patch.reasoning_style = Some(ReasoningStyle::Budget);
            patch.effort_budgets = Some(budget_tiers(rule)?);
        }
        "reasoning_effort_to_model_suffix" => {
            let rules = field::<Vec<_>>(rule, "rules")?.unwrap_or_default();
            if rules.is_empty() {
                return Err("reasoning_effort_to_model_suffix.rules must not be empty".into());
            }
            patch.effort_model_suffixes = Some(rules);
        }
        "role_developer_to_system" => patch.system_role_wire = Some(SystemRoleWire::System),
        "role_system_to_developer" => patch.system_role_wire = Some(SystemRoleWire::Developer),
        "role_merge_consecutive" => patch.merge_consecutive_roles = Some(true),
        "prompt_append_empty_user" => {
            patch.append_empty_user =
                Some(field(rule, "content")?.unwrap_or_else(|| " ".to_owned()));
        }
        "prompt_strip_orphaned_tool_calls" => patch.strip_orphaned_tool_calls = Some(true),
        "field_custom_tools_to_function" => patch.custom_tools_lowering = Some(config(rule)?),
        "field_alias_reserved_tool_names" => {
            patch.tool_name_aliases = Some(field(rule, "aliases")?.unwrap_or_else(|| {
                BTreeMap::from([("view_image".to_owned(), "client_view_image".to_owned())])
            }));
        }
        "stream_force" => {
            patch.force_upstream_stream = Some(field(rule, "enabled")?.unwrap_or(true))
        }
        "reasoning_from_think_xml" => patch.chat_think_xml_tag = Some(think_tag(rule)?),
        "image_markdown_to_output" => patch.extract_markdown_images = Some(true),
        _ => unreachable!(),
    }
    let entry = ScopedCapabilityOverride {
        enabled: rule.enabled,
        models: rule.models.take(),
        patch,
    };
    if entry.patch.custom_tools_lowering.is_some() || entry.patch.tool_name_aliases.is_some() {
        // Pair only opposite phases from this list, consuming each match exactly once.
        if let Some(index) = unpaired
            .iter()
            .position(|&(phase, index)| phase != rule.phase && caps[index] == entry)
        {
            unpaired.swap_remove(index);
            return Ok(true);
        }
        unpaired.push((rule.phase, caps.len()));
    }
    caps.push(entry);
    Ok(true)
}

fn validate_wire_fields(
    sse_max_frame_length: Option<usize>,
    chat_think_xml_tag: Option<&str>,
    assistant_image_markdown_template: Option<&str>,
    prefix: &str,
) -> Result<(), String> {
    if sse_max_frame_length == Some(0) {
        return Err(format!("{prefix}.sse_max_frame_length must be >= 1"));
    }
    if chat_think_xml_tag.is_some_and(|tag| tag.trim().is_empty()) {
        return Err(format!(
            "{prefix}.chat_think_xml_tag must be a non-empty string"
        ));
    }
    if assistant_image_markdown_template.is_some_and(str::is_empty) {
        return Err(format!(
            "{prefix}.assistant_image_markdown_template must be a non-empty string"
        ));
    }
    Ok(())
}

pub fn validate_downstream_wire(wire: &DownstreamWireOptions) -> Result<(), String> {
    validate_wire_fields(
        wire.sse_max_frame_length,
        wire.chat_think_xml_tag.as_deref(),
        wire.assistant_image_markdown_template.as_deref(),
        "downstream_wire",
    )?;
    for (index, entry) in wire.model_overrides.iter().enumerate() {
        validate_wire_fields(
            entry.options.sse_max_frame_length,
            entry.options.chat_think_xml_tag.as_deref(),
            entry.options.assistant_image_markdown_template.as_deref(),
            &format!("downstream_wire.model_overrides[{index}]"),
        )?;
    }
    Ok(())
}

pub fn validate_capability_overrides(overrides: &[ScopedCapabilityOverride]) -> Result<(), String> {
    for (index, entry) in overrides.iter().enumerate() {
        entry.validate().map_err(|(field, message)| {
            format!("capability_overrides[{index}].{field}: {message}")
        })?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "legacy_tests.rs"]
mod tests;
