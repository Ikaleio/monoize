use super::ParsedModelId;
use crate::glob::case_sensitive_glob_match;
use crate::urp::encode::openai_chat::ChatDialect;
use crate::urp::reasoning::ReasoningBudgetTiers;
use crate::urp::{ProviderProtocol, ReasoningEffort};
use serde::{Deserialize, Serialize};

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
    pub supported_efforts: Option<Vec<ReasoningEffort>>,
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
    pub stream_options_include_usage: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens_field: Option<MaxTokensField>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_reasoning_details: Option<bool>,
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
                requires_call_signatures,
                supports_media_resolution,
                image_output,
                extended_image_ratios,
                responses_image_tool_model_passthrough,
                stream_options_include_usage,
                max_tokens_field,
                chat_reasoning_details,
            ],
            optional: [
                budget_min,
                budget_max,
                effort_budgets,
                default_max_tokens,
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
        $( $dst.$o = $later.$o.or($earlier.$o); )*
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
        if let Some(tiers) = self.effort_budgets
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
        Ok(())
    }

    pub(super) fn apply_scalars_to(&self, caps: &mut ResolvedModelCapabilities) {
        apply_capability_scalars!(caps, self, caps, unwrap_or);
        if let Some(sampling) = &self.sampling {
            sampling.apply_to(&mut caps.sampling);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedModelCapabilities {
    pub reasoning_style: ReasoningStyle,
    #[serde(default)]
    pub supported_efforts: Vec<ReasoningEffort>,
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
    pub requires_call_signatures: bool,
    pub supports_media_resolution: bool,
    pub image_output: bool,
    #[serde(default)]
    pub image_sizes: Vec<String>,
    pub extended_image_ratios: bool,
    pub responses_image_tool_model_passthrough: bool,
    pub stream_options_include_usage: bool,
    pub max_tokens_field: MaxTokensField,
    pub chat_reasoning_details: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct RuleMatcher {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<ProviderProtocol>,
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
        protocol: ProviderProtocol,
        dialect: Option<ChatDialect>,
        model: &ParsedModelId,
    ) -> bool {
        if self.protocol.is_some_and(|expected| expected != protocol)
            || self.chat_dialect.is_some_and(|expected| {
                protocol != ProviderProtocol::ChatCompletion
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
    pub fn validate(&self) -> Result<(), String> {
        let matcher = &self.matcher;
        if self.id.trim().is_empty() {
            return Err("rule ID must not be blank".into());
        }
        if matcher.chat_dialect.is_some()
            && matcher
                .protocol
                .is_some_and(|p| p != ProviderProtocol::ChatCompletion)
        {
            return Err("chat_dialect requires the chat_completion protocol".into());
        }
        if [&matcher.exact_model, &matcher.glob_pattern, &matcher.family]
            .into_iter()
            .flatten()
            .chain(&matcher.required_tags)
            .chain(&matcher.excluded_tags)
            .any(|value| value.trim().is_empty())
        {
            return Err("matcher names, patterns and tags must not be blank".into());
        }
        if matcher
            .required_tags
            .iter()
            .any(|tag| matcher.excluded_tags.contains(tag))
        {
            return Err("required_tags and excluded_tags must not overlap".into());
        }
        if matcher
            .min_version
            .zip(matcher.max_version_exclusive)
            .is_some_and(|(min, max)| min >= max)
        {
            return Err("min_version must be less than max_version_exclusive".into());
        }
        self.patch.validate().map_err(|(_, message)| message.into())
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
