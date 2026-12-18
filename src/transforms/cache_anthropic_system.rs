use crate::transforms::anthropic_cache::{anthropic_slot_count, impl_anthropic_cache_transform};
use crate::urp::{Node, OrdinaryRole};

impl_anthropic_cache_transform! {
    /// Marks the last system or developer carrier unless the client already marked it.
    /// Respects the max-4 cache breakpoint limit.
    struct CacheAnthropicSystemTransform;
    type_id: "cache_anthropic_system",
    display_name: &[
        ("en", "Auto-cache: Anthropic system prompt"),
        ("zh", "自动缓存：Anthropic 系统提示词"),
    ],
    display_description: &[
        (
            "en",
            "Inserts an Anthropic ephemeral cache_control breakpoint on the last system or developer node so the stable system prefix can be cached.",
        ),
        (
            "zh",
            "在最后一个 system/developer 节点插入 Anthropic ephemeral cache_control 缓存断点，使稳定的系统前缀可以被缓存。",
        ),
    ],
    apply: |req, cfg| {
        let system_idx = req.input.iter_mut().rposition(|node| {
            matches!(
                node.role(),
                Some(OrdinaryRole::System | OrdinaryRole::Developer)
            ) && !matches!(node, Node::Text { content, .. } if content.is_empty())
                && node.cache_breakpoint_mut().is_some()
        });
        let Some(idx) = system_idx else {
            return Ok(());
        };

        let slot_free = anthropic_slot_count(req) < 4;
        let slot = req.input[idx]
            .cache_breakpoint_mut()
            .expect("checked marker carrier");
        cfg.apply_breakpoint(slot, slot_free);
    }
}
