use crate::urp::{Node, NodeDelta, OrdinaryRole, UrpRequest, UrpResponse, UrpStreamEvent};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::any::Any;
use std::collections::HashMap;
use std::sync::Arc;

mod anthropic_cache;
pub mod cache_anthropic_auto;
pub mod cache_anthropic_system;
pub mod cache_anthropic_tool_use;
pub mod cache_openai_prompt;
pub mod cache_openai_tool_use;
pub mod cache_user_id;
pub mod field_alias_reserved_tool_names;
pub mod field_custom_tools_to_function;
pub mod field_override_max_tokens;
pub mod field_remove;
pub mod field_set;
pub mod image_compress;
pub mod image_enable_openai_generation_tool;
pub mod image_markdown_to_output;
pub mod image_output_to_markdown;
pub mod image_resolve_urls;
pub mod prompt_append_empty_user;
pub mod prompt_inject_system;
pub mod prompt_strip_anthropic_billing_header;
pub mod prompt_strip_orphaned_tool_calls;
pub mod reasoning_content_to_summary;
pub mod reasoning_effort_to_budget;
pub mod reasoning_effort_to_model_suffix;
pub mod reasoning_from_think_xml;
pub mod reasoning_inject_content_field;
pub mod reasoning_strip_encrypted;
pub mod reasoning_strip_input;
pub mod reasoning_strip_output;
pub mod reasoning_summary_heading;
pub mod reasoning_summary_to_raw_cot;
pub mod reasoning_to_think_xml;
pub mod role_developer_to_system;
pub mod role_merge_consecutive;
pub mod role_system_to_developer;
pub mod stream_force;
pub mod stream_split_sse_frames;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Request,
    Response,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransformScope {
    Provider,
    Global,
    ApiKey,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransformRuleConfig {
    pub transform: String,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub models: Option<Vec<String>>,
    pub phase: Phase,
    #[serde(default)]
    pub config: Value,
}

fn default_enabled() -> bool {
    true
}

/// Canonicalization map for historical transform IDs; everything else
/// (including already-canonical IDs and unknown IDs) is returned unchanged.
pub const HISTORICAL_TRANSFORM_ID_MAP: &[(&str, &str)] = &[
    ("append_empty_user_message", "prompt_append_empty_user"),
    (
        "assistant_markdown_images_to_output",
        "image_markdown_to_output",
    ),
    (
        "assistant_output_images_to_markdown",
        "image_output_to_markdown",
    ),
    ("auto_cache_openai", "cache_openai_prompt"),
    ("auto_cache_openai_prompt", "cache_openai_prompt"),
    ("auto_cache_openai_prompt_key", "cache_openai_prompt"),
    ("auto_cache_openai_tool_use", "cache_openai_tool_use"),
    ("auto_cache_system", "cache_anthropic_system"),
    ("auto_cache_tool_use", "cache_anthropic_tool_use"),
    ("auto_cache_user_id", "cache_user_id"),
    ("compress_assistant_output_images", "image_compress_output"),
    ("compress_user_message_images", "image_compress_input"),
    ("developer_to_system_role", "role_developer_to_system"),
    (
        "enable_openai_image_generation_tool",
        "image_enable_openai_generation_tool",
    ),
    ("force_stream", "stream_force"),
    ("inject_system_prompt", "prompt_inject_system"),
    ("merge_consecutive_roles", "role_merge_consecutive"),
    ("openai_prompt_cache", "cache_openai_prompt"),
    ("override_max_tokens", "field_override_max_tokens"),
    (
        "plaintext_reasoning_to_summary",
        "reasoning_content_to_summary",
    ),
    ("reasoning_content_delta", "reasoning_inject_content_field"),
    (
        "remove_anthropic_billing_header",
        "prompt_strip_anthropic_billing_header",
    ),
    (
        "remove_anthropic_billing_headers",
        "prompt_strip_anthropic_billing_header",
    ),
    ("remove_field", "field_remove"),
    ("set_field", "field_set"),
    ("split_sse_frames", "stream_split_sse_frames"),
    (
        "strip_anthropic_billing_header",
        "prompt_strip_anthropic_billing_header",
    ),
    (
        "strip_anthropic_billing_headers",
        "prompt_strip_anthropic_billing_header",
    ),
    (
        "strip_claude_code_billing_header",
        "prompt_strip_anthropic_billing_header",
    ),
    ("strip_encrypted_reasoning", "reasoning_strip_encrypted"),
    ("strip_input_reasoning", "reasoning_strip_input"),
    (
        "strip_orphaned_tool_use",
        "prompt_strip_orphaned_tool_calls",
    ),
    ("strip_reasoning", "reasoning_strip_output"),
    ("system_to_developer_role", "role_system_to_developer"),
    ("think_xml_to_reasoning", "reasoning_from_think_xml"),
];

pub fn canonical_transform_id(transform: &str) -> &str {
    HISTORICAL_TRANSFORM_ID_MAP
        .iter()
        .find(|(historical, _)| *historical == transform)
        .map(|(_, canonical)| *canonical)
        .unwrap_or(transform)
}

pub fn canonicalize_transform_rule(rule: &mut TransformRuleConfig) -> bool {
    let canonical = canonical_transform_id(&rule.transform);
    if canonical == rule.transform {
        return false;
    }
    rule.transform = canonical.to_string();
    true
}

pub fn canonicalize_transform_rules(rules: &mut [TransformRuleConfig]) -> bool {
    // `Iterator::any` would short-circuit on the first rewritten rule and leave
    // later stale IDs untouched, so every rule must be visited unconditionally.
    let mut changed = false;
    for rule in rules.iter_mut() {
        changed |= canonicalize_transform_rule(rule);
    }
    changed
}

pub enum UrpData<'a> {
    Request(&'a mut UrpRequest),
    Response(&'a mut UrpResponse),
    Stream(&'a mut UrpStreamEvent),
}

impl<'a> UrpData<'a> {
    pub fn reborrow(&mut self) -> UrpData<'_> {
        match self {
            Self::Request(v) => UrpData::Request(v),
            Self::Response(v) => UrpData::Response(v),
            Self::Stream(v) => UrpData::Stream(v),
        }
    }
}

pub trait TransformConfig: Send + Sync + 'static {
    fn as_any(&self) -> &dyn Any;
}

pub trait TransformState: Send + Sync {
    fn as_any_mut(&mut self) -> &mut dyn Any;

    fn finalize_stream_event(&mut self, event: UrpStreamEvent) -> Vec<UrpStreamEvent> {
        vec![event]
    }
}

pub fn parse_json_config<T: TransformConfig + serde::de::DeserializeOwned>(
    raw: Value,
) -> Result<Box<dyn TransformConfig>, TransformError> {
    let cfg: T =
        serde_json::from_value(raw).map_err(|e| TransformError::InvalidConfig(e.to_string()))?;
    Ok(Box::new(cfg))
}

pub fn downcast_config<T: TransformConfig>(
    config: &dyn TransformConfig,
) -> Result<&T, TransformError> {
    config
        .as_any()
        .downcast_ref::<T>()
        .ok_or_else(|| TransformError::Apply("invalid config type".to_string()))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmptyConfig {}

impl TransformConfig for EmptyConfig {
    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub struct NoState;

impl TransformState for NoState {
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[derive(Clone)]
pub struct TransformRuntimeContext {
    pub image_transform_cache: Arc<crate::image_transform_cache::ImageTransformCache>,
    pub http_client: reqwest::Client,
    pub upstream_provider_type: Option<crate::config::ProviderType>,
    pub supports_explicit_cache_breakpoints: bool,
}

pub struct ApplyContext<'a> {
    pub phase: Phase,
    pub runtime: &'a TransformRuntimeContext,
    pub config: &'a dyn TransformConfig,
    pub state: &'a mut dyn TransformState,
}

impl<'a> ApplyContext<'a> {
    pub fn config<T: TransformConfig>(&self) -> Result<&'a T, TransformError> {
        downcast_config::<T>(self.config)
    }

    pub fn state<T: TransformState + 'static>(&mut self) -> Result<&mut T, TransformError> {
        self.state
            .as_any_mut()
            .downcast_mut::<T>()
            .ok_or_else(|| TransformError::Apply("invalid stream state".to_string()))
    }
}

/// Localized display metadata entries as `(language, text)` pairs.
/// TF-8a requires at least `en` and `zh` with non-empty text.
pub type LocalizedText = &'static [(&'static str, &'static str)];

#[async_trait]
pub trait Transform: Send + Sync + 'static {
    fn type_id(&self) -> &'static str;
    /// Localized human-readable name per TF-1b / TF-8a.
    fn display_name(&self) -> LocalizedText;
    /// Localized human-readable description per TF-1b / TF-8a.
    fn display_description(&self) -> LocalizedText;
    fn supported_phases(&self) -> &'static [Phase];
    fn supports_target(&self, _target: TransformTarget) -> bool {
        true
    }
    fn supported_scopes(&self) -> &'static [TransformScope] {
        &[TransformScope::Provider, TransformScope::ApiKey]
    }
    fn config_schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        })
    }
    fn parse_config(&self, raw: Value) -> Result<Box<dyn TransformConfig>, TransformError> {
        parse_json_config::<EmptyConfig>(raw)
    }
    fn init_state(&self) -> Box<dyn TransformState> {
        Box::new(NoState)
    }
    async fn apply(&self, data: UrpData<'_>, ctx: ApplyContext<'_>) -> Result<(), TransformError>;
}

#[derive(Debug, thiserror::Error)]
pub enum TransformError {
    #[error("invalid config: {0}")]
    InvalidConfig(String),
    #[error("transform not found: {0}")]
    NotFound(String),
    #[error("transform apply failed: {0}")]
    Apply(String),
}

/// Fixed namespace prefix for dynamically registered custom transforms
/// (CJS-ID-1). Built-in canonical IDs can never collide with it because TF-14
/// forbids `:` in canonical IDs.
pub const CUSTOM_TRANSFORM_ID_PREFIX: &str = "js:";

/// A dynamically registered transform executor (custom `js:` transforms).
/// Unlike [`Transform`], display metadata lives outside this trait; the
/// pipeline only needs declared phases, state construction, and application.
/// The raw rule `config` value is passed through unparsed (CJS-JS-1).
#[async_trait]
pub trait DynTransform: Send + Sync {
    fn declared_phases(&self) -> &[Phase];
    fn init_state(&self) -> Box<dyn TransformState>;
    async fn apply(
        &self,
        data: UrpData<'_>,
        phase: Phase,
        context: &TransformRuntimeContext,
        config: &Value,
        state: &mut dyn TransformState,
    ) -> Result<(), TransformError>;
}

/// Resolves enabled `js:` transforms at execution time. Implemented by the
/// custom-transform snapshot; kept as a trait so this module stays free of a
/// dependency on the custom-transform store.
pub trait CustomTransformSource: Send + Sync {
    fn resolve_custom(&self, id: &str) -> Option<Arc<dyn DynTransform>>;
}

/// A single immutable lookup source for one attempt, including enabled JS rules.
#[derive(Clone, Copy)]
pub struct TransformResolver<'a> {
    builtin: &'a TransformRegistry,
    custom: Option<&'a dyn CustomTransformSource>,
}

impl<'a> TransformResolver<'a> {
    pub fn new(builtin: &'a TransformRegistry, custom: &'a dyn CustomTransformSource) -> Self {
        Self {
            builtin,
            custom: Some(custom),
        }
    }

    fn compile(
        &self,
        rule: &TransformRuleConfig,
        target: TransformTarget,
    ) -> Result<Option<CompiledStep>, TransformError> {
        let id = canonical_transform_id(&rule.transform);
        if let Some(transform) = self.builtin.get(id) {
            if !transform.supported_phases().contains(&rule.phase)
                || !transform.supports_target(target)
            {
                return Ok(None);
            }
            let config = transform.parse_config(rule.config.clone())?;
            return Ok(Some(CompiledStep::Builtin(Arc::clone(transform), config)));
        }
        if !id.starts_with(CUSTOM_TRANSFORM_ID_PREFIX) {
            return Err(TransformError::NotFound(id.to_owned()));
        }
        // The snapshot excludes deleted and disabled scripts. Keep the resolved
        // executor alive even if the snapshot changes while upstream is running.
        let Some(transform) = self.custom.and_then(|source| source.resolve_custom(id)) else {
            tracing::warn!(
                transform_id = id,
                "skipping unresolved custom transform rule"
            );
            return Ok(None);
        };
        if !transform.declared_phases().contains(&rule.phase) {
            return Ok(None);
        }
        Ok(Some(CompiledStep::Custom {
            id: id.into(),
            transform,
            config: rule.config.clone(),
        }))
    }

    /// Resolve the ordered rules once. A probe only runs the request phase.
    pub fn plan(
        &self,
        [provider, global, key]: [&[TransformRuleConfig]; 3],
        model: &str,
        target: TransformTarget,
        only_phase: Option<Phase>,
    ) -> Result<TransformPlan, TransformError> {
        let mut steps = Vec::new();
        for (scope, rules) in [
            (TransformScope::Provider, provider),
            (TransformScope::Global, global),
            (TransformScope::ApiKey, key),
        ] {
            for rule in rules {
                if !rule.enabled || only_phase.is_some_and(|phase| phase != rule.phase) {
                    continue;
                }
                if let Some(patterns) = &rule.models
                    && !patterns
                        .iter()
                        .any(|pattern| model_glob_match(pattern, model))
                {
                    continue;
                }
                if let Some(kind) = self.compile(rule, target)? {
                    steps.push(PlannedRule {
                        scope,
                        phase: rule.phase,
                        kind,
                    });
                }
            }
        }
        Ok(TransformPlan { target, steps })
    }
}

impl<'a> From<&'a TransformRegistry> for TransformResolver<'a> {
    fn from(builtin: &'a TransformRegistry) -> Self {
        Self {
            builtin,
            custom: None,
        }
    }
}

pub struct TransformEntry {
    pub factory: fn() -> Box<dyn Transform>,
}

inventory::collect!(TransformEntry);

pub type TransformRegistry = HashMap<&'static str, Arc<dyn Transform>>;

pub fn registry() -> TransformRegistry {
    let mut map = HashMap::new();
    for entry in inventory::iter::<TransformEntry> {
        let transform = (entry.factory)();
        let type_id = Transform::type_id(&*transform);
        let std::collections::hash_map::Entry::Vacant(slot) = map.entry(type_id) else {
            panic!("duplicate transform registration: {type_id}");
        };
        slot.insert(Arc::<dyn Transform>::from(transform));
    }
    map
}

#[derive(Debug, Clone, Copy)]
pub struct TransformTarget {
    pub provider_type: crate::config::ProviderType,
    pub supports_explicit_cache_breakpoints: bool,
}

/// The canonical chain for capture, request execution and either response path.
pub struct TransformPlan {
    pub target: TransformTarget,
    steps: Vec<PlannedRule>,
}

struct PlannedRule {
    scope: TransformScope,
    phase: Phase,
    kind: CompiledStep,
}

enum CompiledStep {
    Builtin(Arc<dyn Transform>, Box<dyn TransformConfig>),
    Custom {
        id: Box<str>,
        transform: Arc<dyn DynTransform>,
        config: Value,
    },
}

impl CompiledStep {
    fn id(&self) -> &str {
        match self {
            Self::Builtin(transform, _) => Transform::type_id(transform.as_ref()),
            Self::Custom { id, .. } => id,
        }
    }

    async fn apply(
        &self,
        data: UrpData<'_>,
        phase: Phase,
        context: &TransformRuntimeContext,
        state: &mut dyn TransformState,
    ) -> Result<(), TransformError> {
        match self {
            Self::Builtin(transform, config) => {
                transform
                    .apply(
                        data,
                        ApplyContext {
                            phase,
                            runtime: context,
                            config: config.as_ref(),
                            state,
                        },
                    )
                    .await
            }
            Self::Custom {
                transform, config, ..
            } => transform.apply(data, phase, context, config, state).await,
        }
    }

    fn init_state(&self) -> Box<dyn TransformState> {
        match self {
            Self::Builtin(transform, _) => transform.init_state(),
            Self::Custom { transform, .. } => transform.init_state(),
        }
    }
}

impl TransformPlan {
    /// Configuration-free rule metadata, in the same order as execution within each phase.
    pub fn rules(&self) -> impl Iterator<Item = (TransformScope, &str, Phase)> {
        self.steps
            .iter()
            .map(|step| (step.scope, step.kind.id(), step.phase))
    }

    pub fn has_phase(&self, phase: Phase) -> bool {
        self.steps.iter().any(|step| step.phase == phase)
    }

    /// Use the first matching frame rule's already validated configuration.
    pub fn sse_max_frame_length(&self) -> Option<usize> {
        self.steps.iter().find_map(|step| match &step.kind {
            CompiledStep::Builtin(_, config) if step.phase == Phase::Response => config
                .as_any()
                .downcast_ref::<stream_split_sse_frames::Config>()
                .map(|config| config.max_frame_length),
            _ => None,
        })
    }

    /// Same-channel retries reuse the plan but never share mutable transform state.
    pub async fn apply(
        &self,
        mut data: UrpData<'_>,
        phase: Phase,
        context: &TransformRuntimeContext,
    ) -> Result<(), TransformError> {
        for step in self.steps.iter().filter(|step| step.phase == phase) {
            let mut state = step.kind.init_state();
            step.kind
                .apply(data.reborrow(), phase, context, state.as_mut())
                .await?;
        }
        Ok(())
    }

    /// Transfer only response executors to the stream, with one persistent state per step.
    pub fn into_stream_steps(self) -> Vec<CompiledStreamTransform> {
        self.steps
            .into_iter()
            .filter(|step| step.phase == Phase::Response)
            .map(|step| CompiledStreamTransform {
                state: step.kind.init_state(),
                kind: step.kind,
            })
            .collect()
    }
}

pub struct CompiledStreamTransform {
    kind: CompiledStep,
    state: Box<dyn TransformState>,
}

async fn run_stream_step(
    events: Vec<UrpStreamEvent>,
    step: &CompiledStep,
    phase: Phase,
    context: &TransformRuntimeContext,
    state: &mut dyn TransformState,
) -> Result<Vec<UrpStreamEvent>, TransformError> {
    let mut next_events = Vec::with_capacity(events.len());
    for mut event in events {
        step.apply(UrpData::Stream(&mut event), phase, context, state)
            .await?;
        next_events.extend(state.finalize_stream_event(event));
    }
    Ok(next_events)
}

pub async fn apply_compiled_stream_transforms(
    initial_event: UrpStreamEvent,
    steps: &mut [CompiledStreamTransform],
    phase: Phase,
    context: &TransformRuntimeContext,
) -> Result<Vec<UrpStreamEvent>, TransformError> {
    let mut events = vec![initial_event];
    for step in steps {
        events = run_stream_step(events, &step.kind, phase, context, step.state.as_mut()).await?;
    }
    Ok(events)
}

pub fn model_glob_match(pattern: &str, model: &str) -> bool {
    crate::glob::case_sensitive_glob_match(pattern, model)
}

pub fn text_node(role: OrdinaryRole, content: impl Into<String>) -> Node {
    Node::Text {
        logprobs: None,
        signature: None,
        citations: Vec::new(),
        id: None,
        role,
        content: content.into(),
        phase: None,
        extra_body: HashMap::new(),
        cache_breakpoint: None,
    }
}

fn remap_ordinary_role(nodes: &mut [Node], from: OrdinaryRole, to: OrdinaryRole) {
    for node in nodes.iter_mut() {
        match node {
            Node::Text { role, .. }
            | Node::Image { role, .. }
            | Node::Audio { role, .. }
            | Node::File { role, .. }
            | Node::ProviderItem { role, .. }
                if *role == from =>
            {
                *role = to;
            }
            _ => {}
        }
    }
}

pub fn move_system_to_developer_nodes(nodes: &mut [Node]) {
    remap_ordinary_role(nodes, OrdinaryRole::System, OrdinaryRole::Developer);
}

pub fn move_developer_to_system_nodes(nodes: &mut [Node]) {
    remap_ordinary_role(nodes, OrdinaryRole::Developer, OrdinaryRole::System);
}

pub fn strip_reasoning_nodes(nodes: &mut Vec<Node>) {
    nodes.retain(|node| !matches!(node, Node::Reasoning { .. }));
}

pub(super) fn mark_reasoning_chat_content(
    data: UrpData<'_>,
    should_mark: impl Fn(Option<&str>, Option<&str>) -> bool,
) {
    let mark_node = |node: &mut Node| {
        if let Node::Reasoning {
            content,
            summary,
            metadata,
            ..
        } = node
            && should_mark(content.as_deref(), summary.as_deref())
        {
            metadata.chat_content = true;
        }
    };
    match data {
        UrpData::Response(resp) => resp.output.iter_mut().for_each(mark_node),
        UrpData::Stream(UrpStreamEvent::NodeDelta {
            delta:
                NodeDelta::Reasoning {
                    content,
                    summary,
                    metadata,
                    ..
                },
            ..
        }) if should_mark(content.as_deref(), summary.as_deref()) => {
            metadata.chat_content = true;
        }
        UrpData::Stream(UrpStreamEvent::NodeDone { node, .. }) => mark_node(node),
        UrpData::Stream(UrpStreamEvent::ResponseDone { output, .. }) => {
            for entry in output {
                mark_node(&mut entry.node);
            }
        }
        UrpData::Stream(_) | UrpData::Request(_) => {}
    }
}

/// Apply a nested field transform to the typed object, not to a shadow in `extra_body`.
fn edit_experimental_reasoning(
    req: &mut UrpRequest,
    edit: impl FnOnce(&mut HashMap<String, Value>),
) -> Result<(), TransformError> {
    let mut fields = HashMap::new();
    if let Some(value) = req
        .reasoning
        .as_ref()
        .and_then(|r| r.control("experimental"))
    {
        fields.insert("experimental".to_owned(), value);
    }
    edit(&mut fields);
    let value = fields
        .remove("experimental")
        .filter(|v| v.as_object().is_none_or(|obj| !obj.is_empty()));
    if req.reasoning.is_some() || value.is_some() {
        req.reasoning
            .get_or_insert_with(Default::default)
            .set_control("experimental", value)
            .map_err(TransformError::Apply)?;
    }
    Ok(())
}

pub fn set_extra_path(extra: &mut HashMap<String, Value>, path: &str, value: Value) {
    let keys: Vec<&str> = path.split('.').filter(|s| !s.is_empty()).collect();
    if keys.is_empty() {
        return;
    }
    if keys.len() == 1 {
        extra.insert(keys[0].to_string(), value);
        return;
    }

    let first = keys[0].to_string();
    if !extra.contains_key(&first) || !extra[&first].is_object() {
        extra.insert(first.clone(), Value::Object(Map::new()));
    }
    let Some(mut cursor) = extra.get_mut(&first) else {
        return;
    };
    for key in keys.iter().skip(1).take(keys.len().saturating_sub(2)) {
        if !cursor.is_object() {
            *cursor = Value::Object(Map::new());
        }
        let Some(obj) = cursor.as_object_mut() else {
            return;
        };
        let entry = obj
            .entry((*key).to_string())
            .or_insert_with(|| Value::Object(Map::new()));
        cursor = entry;
    }
    if let Some(last_key) = keys.last() {
        if !cursor.is_object() {
            *cursor = Value::Object(Map::new());
        }
        if let Some(obj) = cursor.as_object_mut() {
            obj.insert((*last_key).to_string(), value);
        }
    }
}

pub fn remove_extra_path(extra: &mut HashMap<String, Value>, path: &str) {
    let keys: Vec<&str> = path.split('.').filter(|s| !s.is_empty()).collect();
    if keys.is_empty() {
        return;
    }
    if keys.len() == 1 {
        extra.remove(keys[0]);
        return;
    }
    let first = keys[0];
    let Some(mut current) = extra.get_mut(first) else {
        return;
    };
    for key in keys.iter().skip(1).take(keys.len().saturating_sub(2)) {
        let Some(obj) = current.as_object_mut() else {
            return;
        };
        let Some(next) = obj.get_mut(*key) else {
            return;
        };
        current = next;
    }
    let Some(obj) = current.as_object_mut() else {
        return;
    };
    if let Some(last) = keys.last() {
        obj.remove(*last);
    }
}
