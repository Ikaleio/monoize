use crate::transforms::{
    ApplyContext, Phase, Transform, TransformEntry, TransformError, UrpData, strip_reasoning_nodes,
};
use async_trait::async_trait;

pub struct ReasoningStripInputTransform;

#[async_trait]
impl Transform for ReasoningStripInputTransform {
    fn type_id(&self) -> &'static str {
        "reasoning_strip_input"
    }

    fn display_name(&self) -> crate::transforms::LocalizedText {
        &[
            ("en", "Reasoning: strip from request input"),
            ("zh", "推理：移除请求输入中的推理"),
        ]
    }

    fn display_description(&self) -> crate::transforms::LocalizedText {
        &[
            (
                "en",
                "Removes reasoning nodes from the request input before upstream encoding. Counterpart of reasoning_strip_output.",
            ),
            (
                "zh",
                "在上游编码前移除请求输入中的推理节点。与 reasoning_strip_output 对应。",
            ),
        ]
    }

    fn supported_phases(&self) -> &'static [Phase] {
        &[Phase::Request]
    }

    async fn apply(&self, data: UrpData<'_>, _ctx: ApplyContext<'_>) -> Result<(), TransformError> {
        if let UrpData::Request(req) = data {
            strip_reasoning_nodes(&mut req.input);
        }
        Ok(())
    }
}

inventory::submit!(TransformEntry {
    factory: || Box::new(ReasoningStripInputTransform),
});
