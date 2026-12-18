use crate::transforms::{ApplyContext, Phase, Transform, TransformEntry, TransformError, UrpData};
use crate::urp::Node;
use async_trait::async_trait;
use std::collections::HashSet;

pub struct PromptStripOrphanedToolCallsTransform;

/// Anthropic requires every `tool_use` block to have a corresponding
/// `tool_result` immediately after. When conversations are truncated
/// or the last assistant turn contains tool calls without follow-up
/// results, the API rejects with 400. This transform collects all
/// `tool_result` call_ids in the conversation, then removes any
/// `ToolCall` node whose call_id has no matching result.
#[async_trait]
impl Transform for PromptStripOrphanedToolCallsTransform {
    fn type_id(&self) -> &'static str {
        "prompt_strip_orphaned_tool_calls"
    }

    fn display_name(&self) -> crate::transforms::LocalizedText {
        &[
            ("en", "Prompt: strip orphaned tool calls"),
            ("zh", "提示词：移除孤立工具调用"),
        ]
    }

    fn display_description(&self) -> crate::transforms::LocalizedText {
        &[
            (
                "en",
                "Removes tool-call nodes whose call_id has no matching tool result in the request input.",
            ),
            (
                "zh",
                "移除请求输入中没有对应工具结果 call_id 的工具调用节点。",
            ),
        ]
    }

    fn supported_phases(&self) -> &'static [Phase] {
        &[Phase::Request]
    }

    async fn apply(&self, data: UrpData<'_>, _ctx: ApplyContext<'_>) -> Result<(), TransformError> {
        if let UrpData::Request(req) = data {
            let result_ids: HashSet<String> = req
                .input
                .iter()
                .filter_map(|node| match node {
                    Node::ToolResult { call_id, .. } => Some(call_id.clone()),
                    _ => None,
                })
                .collect();

            req.input.retain(|node| match node {
                Node::ToolCall { call_id, .. } => result_ids.contains(call_id),
                _ => true,
            });
        }
        Ok(())
    }
}

inventory::submit!(TransformEntry {
    factory: || Box::new(PromptStripOrphanedToolCallsTransform),
});
