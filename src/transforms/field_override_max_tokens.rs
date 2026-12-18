use crate::transforms::{
    ApplyContext, Phase, Transform, TransformConfig, TransformEntry, TransformError,
    TransformScope, UrpData, parse_json_config,
};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use std::any::Any;

#[derive(Debug, Deserialize)]
struct Config {
    value: u64,
}

impl TransformConfig for Config {
    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub struct FieldOverrideMaxTokensTransform;

#[async_trait]
impl Transform for FieldOverrideMaxTokensTransform {
    fn type_id(&self) -> &'static str {
        "field_override_max_tokens"
    }

    fn display_name(&self) -> crate::transforms::LocalizedText {
        &[
            ("en", "Field: override max tokens"),
            ("zh", "字段：覆盖最大输出 token"),
        ]
    }

    fn display_description(&self) -> crate::transforms::LocalizedText {
        &[
            (
                "en",
                "Sets the request max output token limit to the configured value.",
            ),
            ("zh", "将请求的最大输出 token 上限设置为配置值。"),
        ]
    }

    fn supported_phases(&self) -> &'static [Phase] {
        &[Phase::Request]
    }

    fn supported_scopes(&self) -> &'static [TransformScope] {
        &[TransformScope::Provider]
    }

    fn config_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": { "value": { "type": "integer", "minimum": 1 } },
            "required": ["value"],
            "additionalProperties": false
        })
    }

    fn parse_config(&self, raw: Value) -> Result<Box<dyn TransformConfig>, TransformError> {
        parse_json_config::<Config>(raw)
    }

    async fn apply(&self, data: UrpData<'_>, ctx: ApplyContext<'_>) -> Result<(), TransformError> {
        let cfg = ctx.config::<Config>()?;
        if let UrpData::Request(req) = data {
            req.max_output_tokens = Some(cfg.value);
        }
        Ok(())
    }
}

inventory::submit!(TransformEntry {
    factory: || Box::new(FieldOverrideMaxTokensTransform),
});
