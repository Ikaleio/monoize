use super::{
    CacheBreakpoint, ImageGenerationOptions, LogprobConfig, Node, ProviderProtocol, RequestContext,
    SamplingConfig,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Visitor};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum StopControl {
    Single(String),
    Multiple(Vec<String>),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UrpRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_generation: Option<ImageGenerationOptions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_modalities: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logprobs: Option<LogprobConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sampling: Option<SamplingConfig>,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions_format: Option<InstructionsFormat>,
    #[serde(
        default,
        skip_serializing,
        deserialize_with = "super::context::discard_wire_context"
    )]
    pub context: RequestContext,
    pub input: Vec<Node>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<ReasoningConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<ToolDefinition>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<ToolChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parallel_tool_calls: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop: Option<StopControl>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verbosity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_format: Option<ResponseFormat>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(flatten)]
    pub extra_body: HashMap<String, Value>,
}

impl UrpRequest {
    pub fn empty_with_model(model: String, stream: Option<bool>) -> Self {
        Self {
            image_generation: None,
            output_modalities: None,
            logprobs: None,
            sampling: None,
            model,
            instructions_format: None,
            context: RequestContext::default(),
            input: Vec::new(),
            stream,
            temperature: None,
            top_p: None,
            max_output_tokens: None,
            reasoning: None,
            tools: None,
            tool_choice: None,
            parallel_tool_calls: None,
            stop: None,
            verbosity: None,
            response_format: None,
            user: None,
            extra_body: HashMap::new(),
        }
    }

    pub fn clone_without_input(&self) -> Self {
        Self {
            image_generation: self.image_generation.clone(),
            output_modalities: self.output_modalities.clone(),
            logprobs: self.logprobs.clone(),
            sampling: self.sampling.clone(),
            model: self.model.clone(),
            instructions_format: self.instructions_format,
            context: self.context.clone(),
            input: Vec::new(),
            stream: self.stream,
            temperature: self.temperature,
            top_p: self.top_p,
            max_output_tokens: self.max_output_tokens,
            reasoning: self.reasoning.clone(),
            tools: self.tools.clone(),
            tool_choice: self.tool_choice.clone(),
            parallel_tool_calls: self.parallel_tool_calls,
            stop: self.stop.clone(),
            verbosity: self.verbosity.clone(),
            response_format: self.response_format.clone(),
            user: self.user.clone(),
            extra_body: self.extra_body.clone(),
        }
    }
}

macro_rules! reasoning_wire_enum {
    ($name:ident { $($variant:ident => $wire:literal $(| $alias:literal)*),+ $(,)? }) => {
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        pub enum $name {
            $($variant,)+
            Custom(String),
        }

        impl $name {
            /// Parse a wire value, preserving unrecognized strings.
            pub fn from_wire(value: &str) -> Self {
                Self::known_wire(value).unwrap_or_else(|| Self::Custom(value.to_owned()))
            }

            /// Return the canonical wire value, or the original custom string.
            pub fn as_str(&self) -> &str {
                match self {
                    $(Self::$variant => $wire,)+
                    Self::Custom(value) => value,
                }
            }

            fn known_wire(value: &str) -> Option<Self> {
                match value {
                    $($wire $(| $alias)* => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(self.as_str())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                struct WireVisitor;

                impl Visitor<'_> for WireVisitor {
                    type Value = $name;

                    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                        formatter.write_str("a reasoning control string")
                    }

                    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
                        Ok($name::from_wire(value))
                    }

                    fn visit_string<E>(self, value: String) -> Result<Self::Value, E> {
                        Ok($name::known_wire(&value).unwrap_or($name::Custom(value)))
                    }
                }

                deserializer.deserialize_str(WireVisitor)
            }
        }
    };
}

reasoning_wire_enum!(ReasoningEffort {
    None => "none",
    Minimal => "minimal" | "minimum",
    Low => "low",
    Medium => "medium",
    High => "high",
    XHigh => "xhigh",
    Max => "max",
});

reasoning_wire_enum!(ReasoningMode {
    Enabled => "enabled",
    Disabled => "disabled",
    Adaptive => "adaptive",
    BetweenTools => "between_tools",
});

reasoning_wire_enum!(ReasoningSummaryMode {
    Auto => "auto",
    Concise => "concise",
    Detailed => "detailed",
    None => "none",
});

reasoning_wire_enum!(ReasoningDisplay {
    Summarized => "summarized",
    Omitted => "omitted",
});

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersistentReasoning {
    pub deadline: String,
    #[serde(flatten)]
    pub extra_body: HashMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReasoningExperimental {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persistent: Option<PersistentReasoning>,
    #[serde(flatten)]
    pub extra_body: HashMap<String, Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ReasoningConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<ReasoningEffort>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<ReasoningSummaryMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<ReasoningMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<ReasoningDisplay>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub experimental: Option<ReasoningExperimental>,
    #[serde(flatten)]
    pub extra_body: HashMap<String, Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstructionsFormat {
    Text,
    Items,
    Null,
}

impl ReasoningConfig {
    pub fn is_control(field: &str) -> bool {
        matches!(
            field,
            "effort" | "summary" | "mode" | "budget_tokens" | "display" | "experimental"
        )
    }

    pub(crate) fn persistent(&self) -> Option<&PersistentReasoning> {
        self.experimental.as_ref()?.persistent.as_ref()
    }

    pub fn disabled(&self) -> bool {
        matches!(self.effort, Some(ReasoningEffort::None))
            || matches!(self.mode, Some(ReasoningMode::Disabled))
    }

    pub fn control(&self, field: &str) -> Option<Value> {
        let wire = match field {
            "effort" => self.effort.as_ref().map(ReasoningEffort::as_str),
            "summary" => self.summary.as_ref().map(ReasoningSummaryMode::as_str),
            "mode" => self.mode.as_ref().map(ReasoningMode::as_str),
            "display" => self.display.as_ref().map(ReasoningDisplay::as_str),
            "experimental" => return self.experimental.as_ref().map(|v| serde_json::json!(v)),
            "budget_tokens" => return self.budget_tokens.map(Value::from),
            _ => None,
        };
        wire.map(Value::from)
    }

    pub fn set_control(&mut self, field: &str, value: Option<Value>) -> Result<bool, String> {
        let value = value.as_ref().filter(|v| !v.is_null());
        let wire = || {
            value
                .map(|v| {
                    v.as_str()
                        .ok_or_else(|| format!("reasoning.{field} must be a string"))
                })
                .transpose()
        };
        match field {
            "effort" => self.effort = wire()?.map(ReasoningEffort::from_wire),
            "summary" => self.summary = wire()?.map(ReasoningSummaryMode::from_wire),
            "mode" => self.mode = wire()?.map(ReasoningMode::from_wire),
            "display" => self.display = wire()?.map(ReasoningDisplay::from_wire),
            "experimental" => {
                self.experimental = value
                    .map(ReasoningExperimental::deserialize)
                    .transpose()
                    .map_err(|error| format!("invalid reasoning.experimental: {error}"))?;
            }
            "budget_tokens" => {
                self.budget_tokens = value
                    .map(|v| {
                        v.as_u64()
                            .ok_or("reasoning.budget_tokens must be an unsigned integer")
                    })
                    .transpose()?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDefinition {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<ToolDefinition>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_protocol: Option<ProviderProtocol>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<Value>,
    #[serde(rename = "type")]
    pub tool_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function: Option<FunctionDefinition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom: Option<CustomToolDefinition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_breakpoint: Option<CacheBreakpoint>,
    #[serde(default, flatten)]
    pub extra_body: HashMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionDefinition {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameters: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_schema: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strict: Option<bool>,
    #[serde(default, flatten)]
    pub extra_body: HashMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomToolDefinition {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<Value>,
    #[serde(default, flatten)]
    pub extra_body: HashMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolChoiceMode {
    Auto,
    Required,
    None,
    Validated,
    Custom(String),
}

impl ToolChoiceMode {
    pub fn from_wire(value: &str) -> Self {
        match value {
            "auto" => Self::Auto,
            "required" => Self::Required,
            "none" => Self::None,
            "validated" => Self::Validated,
            value => Self::Custom(value.to_owned()),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Auto => "auto",
            Self::Required => "required",
            Self::None => "none",
            Self::Validated => "validated",
            Self::Custom(value) => value,
        }
    }
}

#[derive(Debug, Clone)]
pub enum ToolSelector {
    Function {
        name: String,
        namespace: Option<String>,
        extra_body: HashMap<String, Value>,
    },
    Custom {
        name: String,
        namespace: Option<String>,
        extra_body: HashMap<String, Value>,
    },
    Builtin {
        tool_type: String,
        name: Option<String>,
        extra_body: HashMap<String, Value>,
    },
    Raw(Value),
}

#[derive(Debug, Clone)]
pub enum ToolChoice {
    Mode(ToolChoiceMode),
    Specific {
        selector: ToolSelector,
        extra_body: HashMap<String, Value>,
    },
    AllowedTools {
        mode: ToolChoiceMode,
        tools: Vec<ToolSelector>,
        extra_body: HashMap<String, Value>,
    },
    Raw(Value),
}

impl ToolSelector {
    pub fn function(name: String) -> Self {
        Self::Function {
            name,
            namespace: None,
            extra_body: HashMap::from([("function".to_owned(), Value::Object(Map::new()))]),
        }
    }

    pub(crate) fn nest(&mut self) {
        let (kind, extra) = match self {
            Self::Function { extra_body, .. } => ("function", extra_body),
            Self::Custom { extra_body, .. } => ("custom", extra_body),
            _ => return,
        };
        extra
            .entry(kind.to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
    }

    pub(crate) fn convert_custom_to_function(&mut self) {
        if let Self::Custom {
            name,
            namespace,
            extra_body,
        } = self
        {
            let mut extra_body = std::mem::take(extra_body);
            if let Some(nested) = extra_body.remove("custom") {
                extra_body.insert("function".to_owned(), nested);
            }
            *self = Self::Function {
                name: std::mem::take(name),
                namespace: namespace.take(),
                extra_body,
            };
        }
    }

    fn from_value(value: Value) -> Self {
        let Value::Object(mut obj) = value else {
            return Self::Raw(value);
        };
        let Some(kind) = obj.get("type").and_then(Value::as_str) else {
            return Self::Raw(Value::Object(obj));
        };
        match kind {
            "function" | "custom" => {
                let is_function = kind == "function";
                let key = if is_function { "function" } else { "custom" };
                let name = obj
                    .get_mut(key)
                    .and_then(Value::as_object_mut)
                    .and_then(|nested| take_string(nested, "name"))
                    .or_else(|| take_string(&mut obj, "name"));
                let Some(name) = name else {
                    return Self::Raw(Value::Object(obj));
                };
                let namespace = take_string(&mut obj, "namespace").or_else(|| {
                    obj.get_mut(key)
                        .and_then(Value::as_object_mut)
                        .and_then(|nested| take_string(nested, "namespace"))
                });
                obj.remove("type");
                let extra_body = obj.into_iter().collect();
                if is_function {
                    Self::Function {
                        name,
                        namespace,
                        extra_body,
                    }
                } else {
                    Self::Custom {
                        name,
                        namespace,
                        extra_body,
                    }
                }
            }
            "auto" | "required" | "any" | "none" | "validated" | "allowed_tools" => {
                Self::Raw(Value::Object(obj))
            }
            _ => {
                let Some(tool_type) = take_string(&mut obj, "type") else {
                    unreachable!()
                };
                let name = take_string(&mut obj, "name");
                Self::Builtin {
                    tool_type,
                    name,
                    extra_body: obj.into_iter().collect(),
                }
            }
        }
    }

    pub(crate) fn to_value(&self, nested: Option<bool>) -> Value {
        let (kind, name, namespace, extra) = match self {
            Self::Function {
                name,
                namespace,
                extra_body,
            } => ("function", name, namespace, extra_body),
            Self::Custom {
                name,
                namespace,
                extra_body,
            } => ("custom", name, namespace, extra_body),
            Self::Builtin {
                tool_type,
                name,
                extra_body,
            } => {
                let mut out = cloned_choice_fields(extra_body);
                out.insert("type".into(), Value::String(tool_type.clone()));
                if let Some(name) = name {
                    out.insert("name".into(), Value::String(name.clone()));
                }
                return Value::Object(out);
            }
            Self::Raw(value) => return value.clone(),
        };
        let mut out = cloned_choice_fields(extra);
        out.insert("type".into(), Value::String(kind.to_owned()));
        let use_nested = nested.unwrap_or_else(|| out.get(kind).is_some_and(Value::is_object));
        if use_nested {
            if let Some(inner) = out
                .entry(kind)
                .or_insert_with(|| Value::Object(Map::new()))
                .as_object_mut()
            {
                inner.insert("name".into(), Value::String(name.clone()));
            }
        } else {
            out.remove(kind);
            out.insert("name".into(), Value::String(name.clone()));
        }
        if let Some(namespace) = namespace {
            out.insert("namespace".into(), Value::String(namespace.clone()));
        }
        Value::Object(out)
    }
}

impl ToolChoice {
    pub fn specific(selector: ToolSelector) -> Self {
        Self::Specific {
            selector,
            extra_body: HashMap::new(),
        }
    }

    pub(crate) fn nest(&mut self) {
        if let Self::AllowedTools { extra_body, .. } = self {
            extra_body
                .entry("allowed_tools".into())
                .or_insert_with(|| Value::Object(Map::new()));
        }
        for selector in self.selectors_mut() {
            selector.nest();
        }
    }

    pub(crate) fn selectors_mut(&mut self) -> &mut [ToolSelector] {
        match self {
            Self::Specific { selector, .. } => std::slice::from_mut(selector),
            Self::AllowedTools { tools, .. } => tools,
            _ => &mut [],
        }
    }

    pub(crate) fn from_value(value: Value) -> Self {
        match value {
            Value::String(mode) => Self::Mode(ToolChoiceMode::from_wire(&mode)),
            Value::Object(mut obj)
                if obj.get("type").and_then(Value::as_str) == Some("allowed_tools") =>
            {
                let wrapped = obj.contains_key("allowed_tools");
                let Some(payload) = (if wrapped {
                    obj.get_mut("allowed_tools").and_then(Value::as_object_mut)
                } else {
                    Some(&mut obj)
                }) else {
                    return Self::Raw(Value::Object(obj));
                };
                if !payload.get("mode").is_some_and(Value::is_string)
                    || !payload.get("tools").is_some_and(Value::is_array)
                {
                    return Self::Raw(Value::Object(obj));
                }
                let Some(mode) = take_string(payload, "mode") else {
                    unreachable!()
                };
                let Some(Value::Array(tools)) = payload.remove("tools") else {
                    unreachable!()
                };
                obj.remove("type");
                Self::AllowedTools {
                    mode: ToolChoiceMode::from_wire(&mode),
                    tools: tools.into_iter().map(ToolSelector::from_value).collect(),
                    extra_body: obj.into_iter().collect(),
                }
            }
            value => match ToolSelector::from_value(value) {
                ToolSelector::Raw(value) => Self::Raw(value),
                selector => Self::specific(selector),
            },
        }
    }

    pub(crate) fn to_value(&self, nested: Option<bool>) -> Value {
        match self {
            Self::Mode(mode) => Value::String(mode.as_str().to_owned()),
            Self::Raw(value) => value.clone(),
            Self::Specific {
                selector,
                extra_body,
            } => {
                let mut value = selector.to_value(nested);
                if let Value::Object(obj) = &mut value {
                    for (key, value) in extra_body {
                        obj.entry(key).or_insert_with(|| value.clone());
                    }
                }
                value
            }
            Self::AllowedTools {
                mode,
                tools,
                extra_body,
            } => {
                let mut obj = cloned_choice_fields(extra_body);
                obj.insert("type".into(), Value::String("allowed_tools".into()));
                let use_nested = nested
                    .unwrap_or_else(|| obj.get("allowed_tools").is_some_and(Value::is_object));
                let payload = if use_nested {
                    obj.remove("mode");
                    obj.remove("tools");
                    if !obj.get("allowed_tools").is_some_and(Value::is_object) {
                        obj.insert("allowed_tools".into(), Value::Object(Map::new()));
                    }
                    obj.get_mut("allowed_tools")
                        .and_then(Value::as_object_mut)
                        .unwrap()
                } else {
                    if let Some(Value::Object(inner)) = obj.remove("allowed_tools") {
                        for (key, value) in inner {
                            obj.entry(key).or_insert(value);
                        }
                    }
                    &mut obj
                };
                payload.insert("mode".into(), Value::String(mode.as_str().to_owned()));
                payload.insert(
                    "tools".into(),
                    Value::Array(tools.iter().map(|tool| tool.to_value(nested)).collect()),
                );
                Value::Object(obj)
            }
        }
    }
}

impl Serialize for ToolChoice {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.to_value(None).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ToolChoice {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Value::deserialize(deserializer).map(Self::from_value)
    }
}

fn take_string(obj: &mut Map<String, Value>, key: &str) -> Option<String> {
    if obj.get(key).is_some_and(Value::is_string) {
        match obj.remove(key) {
            Some(Value::String(value)) => Some(value),
            _ => unreachable!(),
        }
    } else {
        None
    }
}

fn cloned_choice_fields(fields: &HashMap<String, Value>) -> Map<String, Value> {
    fields
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ResponseFormat {
    Text,
    JsonObject,
    JsonSchema { json_schema: JsonSchemaDefinition },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonSchemaDefinition {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub schema: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strict: Option<bool>,
    #[serde(flatten)]
    pub extra_body: HashMap<String, Value>,
}
