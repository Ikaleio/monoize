use crate::transforms::{
    ApplyContext, Phase, Transform, TransformConfig, TransformEntry, TransformError, UrpData,
};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use std::any::Any;

pub const DEFAULT_MAX_FRAME_LENGTH: usize = 131_072;

#[derive(Debug, Deserialize)]
pub(super) struct Config {
    #[serde(default = "default_max_frame_length")]
    pub(super) max_frame_length: usize,
}

fn default_max_frame_length() -> usize {
    DEFAULT_MAX_FRAME_LENGTH
}

impl TransformConfig for Config {
    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub struct StreamSplitSseFramesTransform;

#[async_trait]
impl Transform for StreamSplitSseFramesTransform {
    fn type_id(&self) -> &'static str {
        "stream_split_sse_frames"
    }

    fn display_name(&self) -> crate::transforms::LocalizedText {
        &[
            ("en", "Stream: split oversized SSE frames"),
            ("zh", "流式：拆分超长 SSE 帧"),
        ]
    }

    fn display_description(&self) -> crate::transforms::LocalizedText {
        &[
            (
                "en",
                "Splits oversized downstream SSE delta payloads into multiple protocol-valid events below the configured frame length.",
            ),
            (
                "zh",
                "将超过配置长度的下游 SSE 增量载荷拆分为多个协议合法的事件。",
            ),
        ]
    }

    fn supported_phases(&self) -> &'static [Phase] {
        &[Phase::Response]
    }

    fn config_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "max_frame_length": {
                    "type": "integer",
                    "minimum": 1
                }
            },
            "additionalProperties": false
        })
    }

    fn parse_config(&self, raw: Value) -> Result<Box<dyn TransformConfig>, TransformError> {
        let cfg: Config = serde_json::from_value(raw)
            .map_err(|e| TransformError::InvalidConfig(e.to_string()))?;
        if cfg.max_frame_length == 0 {
            return Err(TransformError::InvalidConfig(
                "max_frame_length must be >= 1".to_string(),
            ));
        }
        Ok(Box::new(cfg))
    }

    async fn apply(
        &self,
        _data: UrpData<'_>,
        _ctx: ApplyContext<'_>,
    ) -> Result<(), TransformError> {
        Ok(())
    }
}

inventory::submit!(TransformEntry {
    factory: || Box::new(StreamSplitSseFramesTransform),
});
