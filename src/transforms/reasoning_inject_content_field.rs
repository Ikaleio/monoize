use crate::transforms::{
    ApplyContext, Phase, Transform, TransformEntry, TransformError, UrpData,
    mark_reasoning_chat_content,
};
use async_trait::async_trait;

pub struct ReasoningInjectContentFieldTransform;

#[async_trait]
impl Transform for ReasoningInjectContentFieldTransform {
    fn type_id(&self) -> &'static str {
        "reasoning_inject_content_field"
    }

    fn display_name(&self) -> crate::transforms::LocalizedText {
        &[
            ("en", "Reasoning: inject reasoning_content field"),
            ("zh", "推理：注入 reasoning_content 字段"),
        ]
    }

    fn display_description(&self) -> crate::transforms::LocalizedText {
        &[
            (
                "en",
                "Marks reasoning nodes and deltas so Chat Completions encoders emit OpenRouter/DeepSeek-compatible reasoning_content fields.",
            ),
            (
                "zh",
                "标记推理节点与增量，使 Chat Completions 编码器输出 OpenRouter/DeepSeek 兼容的 reasoning_content 字段。",
            ),
        ]
    }

    fn supported_phases(&self) -> &'static [Phase] {
        &[Phase::Response]
    }

    async fn apply(&self, data: UrpData<'_>, _ctx: ApplyContext<'_>) -> Result<(), TransformError> {
        mark_reasoning_chat_content(data, |content, summary| {
            content.is_some_and(|s| !s.is_empty()) || summary.is_some_and(|s| !s.is_empty())
        });
        Ok(())
    }
}

inventory::submit!(TransformEntry {
    factory: || Box::new(ReasoningInjectContentFieldTransform),
});
