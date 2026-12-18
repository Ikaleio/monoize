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
    enabled: bool,
}

impl TransformConfig for Config {
    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub struct StreamForceTransform;

#[async_trait]
impl Transform for StreamForceTransform {
    fn type_id(&self) -> &'static str {
        "stream_force"
    }

    fn display_name(&self) -> crate::transforms::LocalizedText {
        &[
            ("en", "Stream: force streaming mode"),
            ("zh", "流式：强制流式模式"),
        ]
    }

    fn display_description(&self) -> crate::transforms::LocalizedText {
        &[
            (
                "en",
                "Forces the upstream request stream flag to the configured enabled value.",
            ),
            (
                "zh",
                "将上游请求的 stream 标志强制设置为配置的 enabled 值。",
            ),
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
            "properties": { "enabled": { "type": "boolean" } },
            "required": ["enabled"],
            "additionalProperties": false
        })
    }

    fn parse_config(&self, raw: Value) -> Result<Box<dyn TransformConfig>, TransformError> {
        parse_json_config::<Config>(raw)
    }

    async fn apply(&self, data: UrpData<'_>, ctx: ApplyContext<'_>) -> Result<(), TransformError> {
        let cfg = ctx.config::<Config>()?;
        if let UrpData::Request(req) = data {
            req.stream = Some(cfg.enabled);
        }
        Ok(())
    }
}

inventory::submit!(TransformEntry {
    factory: || Box::new(StreamForceTransform),
});
