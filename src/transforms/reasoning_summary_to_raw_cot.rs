use crate::transforms::{
    ApplyContext, Phase, Transform, TransformEntry, TransformError, UrpData,
    mark_reasoning_chat_content,
};
use async_trait::async_trait;

pub struct ReasoningSummaryToRawCotTransform;

#[async_trait]
impl Transform for ReasoningSummaryToRawCotTransform {
    fn type_id(&self) -> &'static str {
        "reasoning_summary_to_raw_cot"
    }

    fn display_name(&self) -> crate::transforms::LocalizedText {
        &[
            ("en", "Reasoning: summary to raw CoT"),
            ("zh", "推理：摘要转原始思维链"),
        ]
    }

    fn display_description(&self) -> crate::transforms::LocalizedText {
        &[
            (
                "en",
                "Marks reasoning summaries for OpenWebUI-compatible raw chain-of-thought emission by downstream Chat encoders.",
            ),
            (
                "zh",
                "标记推理摘要，使下游 Chat 编码器以 OpenWebUI 兼容的原始思维链字段输出。",
            ),
        ]
    }

    fn supported_phases(&self) -> &'static [Phase] {
        &[Phase::Response]
    }

    async fn apply(&self, data: UrpData<'_>, _ctx: ApplyContext<'_>) -> Result<(), TransformError> {
        mark_reasoning_chat_content(data, |_, summary| summary.is_some_and(|s| !s.is_empty()));
        Ok(())
    }
}

inventory::submit!(TransformEntry {
    factory: || Box::new(ReasoningSummaryToRawCotTransform),
});
