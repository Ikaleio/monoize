use crate::transforms::anthropic_cache::{anthropic_slot_count, impl_anthropic_cache_transform};
use crate::urp::Node;

impl_anthropic_cache_transform! {
    /// Mark the last tool result so the cache point follows a growing tool loop.
    /// Respects the max-4 cache breakpoint limit.
    struct CacheAnthropicToolUseTransform;
    type_id: "cache_anthropic_tool_use",
    display_name: &[
        ("en", "Auto-cache: Anthropic tool results"),
        ("zh", "自动缓存：Anthropic 工具结果"),
    ],
    display_description: &[
        (
            "en",
            "On tool-result submissions, inserts an Anthropic ephemeral cache_control breakpoint on the final tool result.",
        ),
        (
            "zh",
            "在提交工具结果时，于最后一个工具结果插入 Anthropic ephemeral cache_control 缓存断点。",
        ),
    ],
    apply: |req, cfg| {
        if !matches!(req.input.last(), Some(Node::ToolResult { .. })) {
            return Ok(());
        }

        let slot_free = anthropic_slot_count(req) < 4;
        let slot = req
            .input
            .last_mut()
            .and_then(Node::cache_breakpoint_mut)
            .expect("checked trailing tool result");
        cfg.apply_breakpoint(slot, slot_free);
    }
}
