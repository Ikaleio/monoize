use super::chat_wire::{ChatWirePath, ChatWirePaths};
use super::{
    CustomToolsLowering, EffortModelSuffixRule, ParsedModelId, SystemRoleWire,
    validate_tool_name_aliases,
};
use crate::glob::case_sensitive_glob_match;
use crate::urp::{ChatDialect, Effort, Protocol, reasoning::ReasoningBudgetTiers};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningStyle {
    Unsupported,
    Effort,
    AdaptiveEffort,
    Budget,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisabledThinkingWire {
    Disabled,
    BetweenTools,
    Omit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaxTokensField {
    MaxCompletionTokens,
    MaxTokens,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct SamplingConstraints {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_temperature: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_top_p: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_top_k: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_temperature: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_allow_top_k: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_top_p_min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_top_p_max: Option<f64>,
}

impl SamplingConstraints {
    fn apply_to(&self, sampling: &mut Self) {
        sampling.allow_temperature = self.allow_temperature.or(sampling.allow_temperature);
        sampling.allow_top_p = self.allow_top_p.or(sampling.allow_top_p);
        sampling.allow_top_k = self.allow_top_k.or(sampling.allow_top_k);
        sampling.thinking_temperature = self.thinking_temperature.or(sampling.thinking_temperature);
        sampling.thinking_allow_top_k = self.thinking_allow_top_k.or(sampling.thinking_allow_top_k);
        sampling.thinking_top_p_min = self.thinking_top_p_min.or(sampling.thinking_top_p_min);
        sampling.thinking_top_p_max = self.thinking_top_p_max.or(sampling.thinking_top_p_max);
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct CapabilityPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_style: Option<ReasoningStyle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supported_efforts: Option<Vec<Effort>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disabled_thinking_wire: Option<DisabledThinkingWire>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_min: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_max: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_can_disable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort_budgets: Option<ReasoningBudgetTiers>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sampling: Option<SamplingConstraints>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rejects_forced_tool_choice_with_adaptive: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_max_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_explicit_cache_breakpoints: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_tool_search: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_priority: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requires_call_signatures: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_media_resolution: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_output: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_sizes: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extended_image_ratios: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub responses_image_tool_model_passthrough: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub responses_default_image_tool_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream_options_include_usage: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens_field: Option<MaxTokensField>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_reasoning_details: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_reasoning_path: Option<ChatWirePath>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_reasoning_summary_path: Option<ChatWirePath>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_encrypted_reasoning_path: Option<ChatWirePath>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_tool_call_signature_path: Option<ChatWirePath>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_summary_request"
    )]
    pub chat_reasoning_summary_request: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_role_wire: Option<SystemRoleWire>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_consecutive_roles: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub append_empty_user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strip_orphaned_tool_calls: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort_model_suffixes: Option<Vec<EffortModelSuffixRule>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_tools_lowering: Option<CustomToolsLowering>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_name_aliases: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub force_upstream_stream: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_think_xml_tag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_think_xml_encode: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extract_markdown_images: Option<bool>,
}

fn deserialize_summary_request<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

macro_rules! apply_capability_scalars {
    ($dst:expr, $later:expr, $earlier:expr, $req:ident) => {
        apply_capability_scalars!(
            @run $dst, $later, $earlier, $req,
            required: [
                reasoning_style,
                disabled_thinking_wire,
                budget_can_disable,
                rejects_forced_tool_choice_with_adaptive,
                supports_explicit_cache_breakpoints,
                supports_tool_search,
                supports_priority,
                requires_call_signatures,
                supports_media_resolution,
                image_output,
                extended_image_ratios,
                responses_image_tool_model_passthrough,
                stream_options_include_usage,
                max_tokens_field,
                chat_reasoning_details,
                merge_consecutive_roles,
                strip_orphaned_tool_calls,
                chat_think_xml_encode,
                extract_markdown_images,
            ],
            optional: [
                budget_min,
                budget_max,
                effort_budgets,
                default_max_tokens,
                responses_default_image_tool_model,
                chat_reasoning_path,
                chat_reasoning_summary_path,
                chat_encrypted_reasoning_path,
                chat_tool_call_signature_path,
                chat_reasoning_summary_request,
                system_role_wire,
                append_empty_user,
                effort_model_suffixes,
                custom_tools_lowering,
                tool_name_aliases,
                force_upstream_stream,
                chat_think_xml_tag,
            ],
        );
    };
    (
        @run $dst:expr, $later:expr, $earlier:expr, $req:ident,
        required: [$($r:ident,)*],
        optional: [$($o:ident,)*],
    ) => {
        // Exhaustive check: adding a field to CapabilityPatch forces updating this list.
        let CapabilityPatch {
            $($r: _,)*
            $($o: _,)*
            supported_efforts: _,
            image_sizes: _,
            sampling: _,
        } = $later;
        $( $dst.$r = $later.$r.$req($earlier.$r); )*
        $( apply_capability_scalars!(@optional $dst.$o, $later.$o, $earlier.$o, $req); )*
    };
    (@optional $dst:expr, $later:expr, $earlier:expr, or) => {
        if $later.is_none() {
            $dst.clone_from(&$earlier);
        }
    };
    (@optional $dst:expr, $later:expr, $earlier:expr, unwrap_or) => {
        if $later.is_some() {
            $dst.clone_from(&$later);
        }
    };
}

impl CapabilityPatch {
    pub(crate) fn is_empty(&self) -> bool {
        self.sampling
            .is_none_or(|sampling| sampling == SamplingConstraints::default())
            && *self
                == Self {
                    sampling: self.sampling,
                    ..Self::default()
                }
    }

    /// Merge an earlier layer without cloning lists superseded by a later layer.
    pub(crate) fn fill_missing_from(&mut self, earlier: &Self) {
        apply_capability_scalars!(self, self, earlier, or);
        if self.supported_efforts.is_none() {
            self.supported_efforts
                .clone_from(&earlier.supported_efforts);
        }
        if self.image_sizes.is_none() {
            self.image_sizes.clone_from(&earlier.image_sizes);
        }
        if let Some(mut sampling) = earlier.sampling {
            if let Some(later) = self.sampling {
                later.apply_to(&mut sampling);
            }
            self.sampling = Some(sampling);
        }
    }

    /// Return the first invalid field path and its error message.
    pub fn validate(&self) -> Result<(), (&'static str, &'static str)> {
        self.validate_fields(true)
    }

    fn validate_wire_quirks(&self) -> Result<(), (&'static str, &'static str)> {
        if let Some(rules) = &self.effort_model_suffixes {
            if rules.is_empty() {
                return Err(("effort_model_suffixes", "rules must not be empty"));
            }
            if rules
                .iter()
                .any(|rule| rule.pattern.is_empty() || rule.suffix.is_empty())
            {
                return Err((
                    "effort_model_suffixes",
                    "rule pattern and suffix must be non-empty strings",
                ));
            }
        }
        if self
            .chat_think_xml_tag
            .as_deref()
            .is_some_and(|tag| tag.trim().is_empty())
        {
            return Err(("chat_think_xml_tag", "tag must be a non-empty string"));
        }
        if let Some(lowering) = &self.custom_tools_lowering {
            lowering
                .validate()
                .map_err(|error| ("custom_tools_lowering.names", error))?;
        }
        if let Some(aliases) = &self.tool_name_aliases {
            validate_tool_name_aliases(aliases).map_err(|error| ("tool_name_aliases", error))?;
        }
        Ok(())
    }

    fn validate_fields(
        &self,
        require_ordered_tiers: bool,
    ) -> Result<(), (&'static str, &'static str)> {
        self.validate_wire_quirks()?;
        if self.budget_max == Some(0)
            || self
                .budget_min
                .zip(self.budget_max)
                .is_some_and(|(min, max)| min > max)
        {
            return Err((
                "budget_max",
                "budget_max must be positive and no less than budget_min",
            ));
        }
        if self.default_max_tokens == Some(0) {
            return Err(("default_max_tokens", "default_max_tokens must be positive"));
        }
        if self
            .responses_default_image_tool_model
            .as_deref()
            .is_some_and(|model| model.trim().is_empty())
        {
            return Err((
                "responses_default_image_tool_model",
                "model must be a non-empty string",
            ));
        }
        if require_ordered_tiers
            && let Some(tiers) = self.effort_budgets
            && !tiers.is_valid()
        {
            return Err((
                "effort_budgets",
                "effort_budgets must be positive and nondecreasing",
            ));
        }
        if let Some(sampling) = &self.sampling {
            if sampling
                .thinking_temperature
                .is_some_and(|value| !value.is_finite() || value < 0.0)
            {
                return Err((
                    "sampling.thinking_temperature",
                    "thinking_temperature must be finite and nonnegative",
                ));
            }
            let bounds_message = "thinking_top_p bounds must be ordered and between 0 and 1";
            if sampling
                .thinking_top_p_min
                .is_some_and(|min| !(0.0..=1.0).contains(&min))
            {
                return Err(("sampling.thinking_top_p_min", bounds_message));
            }
            if sampling
                .thinking_top_p_max
                .is_some_and(|max| !(0.0..=1.0).contains(&max))
            {
                return Err(("sampling.thinking_top_p_max", bounds_message));
            }
            if sampling
                .thinking_top_p_min
                .zip(sampling.thinking_top_p_max)
                .is_some_and(|(min, max)| min > max)
            {
                return Err(("sampling.thinking_top_p_min", bounds_message));
            }
        }
        for (field, path) in [
            ("chat_reasoning_path", &self.chat_reasoning_path),
            (
                "chat_reasoning_summary_path",
                &self.chat_reasoning_summary_path,
            ),
            (
                "chat_encrypted_reasoning_path",
                &self.chat_encrypted_reasoning_path,
            ),
            (
                "chat_tool_call_signature_path",
                &self.chat_tool_call_signature_path,
            ),
        ] {
            if path.as_ref().is_some_and(|path| !path.is_valid()) {
                return Err((
                    field,
                    "path must be 1-8 dot-separated segments of letters, digits, '_' or '-'",
                ));
            }
        }
        if let Some(request) = &self.chat_reasoning_summary_request {
            let field = "chat_reasoning_summary_request";
            let object = request
                .as_object()
                .ok_or((field, "must be a JSON object"))?;
            if serde_json::to_vec(request)
                .expect("JSON value serializes")
                .len()
                > 4096
            {
                return Err((field, "must be at most 4096 bytes when serialized"));
            }
            if ["model", "messages", "stream", "tools"]
                .iter()
                .any(|key| object.contains_key(*key))
            {
                return Err((
                    field,
                    "must not contain top-level keys model, messages, stream, or tools",
                ));
            }
        }
        Ok(())
    }

    pub(super) fn apply_scalars_to(&self, caps: &mut ResolvedModelCapabilities) {
        apply_capability_scalars!(caps, self, caps, unwrap_or);
        caps.declared.efforts |= self.supported_efforts.is_some();
        caps.declared.reasoning |= self.reasoning_style.is_some();
        caps.declared.output |= self.default_max_tokens.is_some();
        caps.declared.tool_search |= self.supports_tool_search.is_some();
        caps.declared.priority |= self.supports_priority.is_some();
        if let Some(sampling) = &self.sampling {
            sampling.apply_to(&mut caps.sampling);
        }
    }
}

impl super::ScopedCapabilityOverride {
    pub fn validate(&self) -> Result<(), (&'static str, &'static str)> {
        // Legacy effort-to-budget rules allowed zero and non-monotonic tier values.
        self.patch.validate_fields(false)
    }
}

/// Distinguishes an explicit model rule (including false or an empty list) from a generic
/// protocol fallback. Only relevant while resolving a route, never part of the wire format.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Declared {
    pub efforts: bool,
    pub restrict_efforts: bool,
    pub reasoning: bool,
    pub output: bool,
    pub tool_search: bool,
    pub priority: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedModelCapabilities {
    #[serde(skip)]
    pub(crate) declared: Declared,
    pub reasoning_style: ReasoningStyle,
    #[serde(default)]
    pub supported_efforts: Vec<Effort>,
    pub disabled_thinking_wire: DisabledThinkingWire,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_min: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_max: Option<u64>,
    pub budget_can_disable: bool,
    /// If absent, use the global reasoning budget tiers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort_budgets: Option<ReasoningBudgetTiers>,
    pub sampling: SamplingConstraints,
    pub rejects_forced_tool_choice_with_adaptive: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_max_tokens: Option<u64>,
    pub supports_explicit_cache_breakpoints: bool,
    #[serde(default)]
    pub supports_tool_search: bool,
    #[serde(default)]
    pub supports_priority: bool,
    pub requires_call_signatures: bool,
    pub supports_media_resolution: bool,
    pub image_output: bool,
    #[serde(default)]
    pub image_sizes: Vec<String>,
    pub extended_image_ratios: bool,
    pub responses_image_tool_model_passthrough: bool,
    /// Model used to price Responses `image_generation` tool usage when the request omits `model`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub responses_default_image_tool_model: Option<String>,
    pub stream_options_include_usage: bool,
    /// `None` follows the client, while `Some(false)` forces a non-streaming upstream.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub force_upstream_stream: Option<bool>,
    pub max_tokens_field: MaxTokensField,
    pub chat_reasoning_details: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_think_xml_tag: Option<String>,
    #[serde(default)]
    pub chat_think_xml_encode: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_reasoning_path: Option<ChatWirePath>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_reasoning_summary_path: Option<ChatWirePath>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_encrypted_reasoning_path: Option<ChatWirePath>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_tool_call_signature_path: Option<ChatWirePath>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_reasoning_summary_request: Option<Value>,
    #[serde(default)]
    pub merge_consecutive_roles: bool,
    #[serde(default)]
    pub strip_orphaned_tool_calls: bool,
    #[serde(default)]
    pub extract_markdown_images: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_role_wire: Option<SystemRoleWire>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub append_empty_user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort_model_suffixes: Option<Vec<EffortModelSuffixRule>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_tools_lowering: Option<CustomToolsLowering>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_name_aliases: Option<BTreeMap<String, String>>,
}

impl ResolvedModelCapabilities {
    /// Whether a model or route rule set the supported effort levels, even to an empty list.
    pub fn has_effort_rule(&self) -> bool {
        self.declared.efforts
    }

    pub(crate) fn chat_wire_paths(&self) -> Option<ChatWirePaths> {
        if self.chat_reasoning_path.is_none()
            && self.chat_reasoning_summary_path.is_none()
            && self.chat_encrypted_reasoning_path.is_none()
            && self.chat_tool_call_signature_path.is_none()
        {
            return None;
        }
        Some(ChatWirePaths {
            content: self.chat_reasoning_path.clone(),
            summary: self.chat_reasoning_summary_path.clone(),
            encrypted: self.chat_encrypted_reasoning_path.clone(),
            tool_signature: self.chat_tool_call_signature_path.clone(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct RuleMatcher {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<Protocol>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_dialect: Option<ChatDialect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exact_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glob_pattern: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_version: Option<(u32, u32)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_version_exclusive: Option<(u32, u32)>,
    #[serde(default)]
    pub required_tags: Vec<String>,
    #[serde(default)]
    pub excluded_tags: Vec<String>,
}

impl RuleMatcher {
    pub fn specificity(&self) -> u32 {
        // Exact identifiers outrank patterns and families; refinements break ties.
        let shape = (u32::from(self.exact_model.is_some()) << 3)
            | (u32::from(self.glob_pattern.is_some()) << 2)
            | (u32::from(self.family.is_some()) << 1)
            | u32::from(self.chat_dialect.is_some());
        let refinements = u32::from(self.protocol.is_some())
            + u32::from(self.min_version.is_some())
            + u32::from(self.max_version_exclusive.is_some())
            + (self.required_tags.len() + self.excluded_tags.len()).min(252) as u32;
        (shape << 8) | refinements
    }

    pub(super) fn matches(
        &self,
        protocol: Option<Protocol>,
        dialect: Option<ChatDialect>,
        model: &ParsedModelId,
    ) -> bool {
        if (self.protocol.is_some() && self.protocol != protocol)
            || self.chat_dialect.is_some_and(|expected| {
                protocol != Some(Protocol::ChatCompletion)
                    || expected != dialect.unwrap_or(ChatDialect::Generic)
            })
            || self
                .exact_model
                .as_ref()
                .is_some_and(|expected| expected != &model.canonical)
            || self
                .family
                .as_ref()
                .is_some_and(|expected| expected != &model.family)
        {
            return false;
        }
        if self.min_version.is_some() || self.max_version_exclusive.is_some() {
            let Some(version) = model.version else {
                return false;
            };
            if self.min_version.is_some_and(|min| version < min)
                || self.max_version_exclusive.is_some_and(|max| version >= max)
            {
                return false;
            }
        }
        self.required_tags
            .iter()
            .all(|tag| model.tags.contains(tag))
            && !self
                .excluded_tags
                .iter()
                .any(|tag| model.tags.contains(tag))
            && self
                .glob_pattern
                .as_ref()
                .is_none_or(|pattern| case_sensitive_glob_match(pattern, &model.canonical))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelCapabilityRule {
    pub id: String,
    pub enabled: bool,
    pub priority: i32,
    pub matcher: RuleMatcher,
    pub patch: CapabilityPatch,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

impl ModelCapabilityRule {
    pub fn validate(&self) -> Result<(), (Option<&'static str>, &'static str)> {
        let matcher = &self.matcher;
        if self.id.trim().is_empty() {
            return Err((None, "rule ID must not be blank"));
        }
        if matcher.chat_dialect.is_some()
            && matcher
                .protocol
                .is_some_and(|p| p != Protocol::ChatCompletion)
        {
            return Err((None, "chat_dialect requires the chat_completion protocol"));
        }
        if [&matcher.exact_model, &matcher.glob_pattern, &matcher.family]
            .into_iter()
            .flatten()
            .chain(&matcher.required_tags)
            .chain(&matcher.excluded_tags)
            .any(|value| value.trim().is_empty())
        {
            return Err((None, "matcher names, patterns and tags must not be blank"));
        }
        if matcher
            .required_tags
            .iter()
            .any(|tag| matcher.excluded_tags.contains(tag))
        {
            return Err((None, "required_tags and excluded_tags must not overlap"));
        }
        if matcher
            .min_version
            .zip(matcher.max_version_exclusive)
            .is_some_and(|(min, max)| min >= max)
        {
            return Err((None, "min_version must be less than max_version_exclusive"));
        }
        self.patch
            .validate()
            .map_err(|(field, message)| (Some(field), message))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelAliasRule {
    pub id: String,
    pub enabled: bool,
    pub priority: i32,
    pub pattern: String,
    pub target_model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

impl ModelAliasRule {
    pub fn validate(&self) -> Result<(), String> {
        if [&self.id, &self.pattern, &self.target_model]
            .into_iter()
            .any(|value| value.trim().is_empty())
        {
            return Err("alias ID, pattern and target model must not be blank".into());
        }
        if self.target_model.contains(['*', '?']) {
            return Err("alias target model must be an identifier, not a glob".into());
        }
        Ok(())
    }
}
