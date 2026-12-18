use crate::config::ProviderType;
use crate::transforms::anthropic_cache::impl_anthropic_cache_transform;

impl_anthropic_cache_transform! {
    struct CacheAnthropicAutoTransform;
    type_id: "cache_anthropic_auto",
    display_name: &[
        ("en", "Auto-cache: Anthropic request"),
        ("zh", "自动缓存：Anthropic 请求"),
    ],
    display_description: &[
        (
            "en",
            "Adds top-level cache_control to Anthropic Messages requests so the cache point follows the last eligible block.",
        ),
        (
            "zh",
            "向 Anthropic Messages 请求顶层添加 cache_control，使缓存断点跟随最后一个可缓存块。",
        ),
    ],
    supports_target: |target| target.provider_type == ProviderType::Messages,
    apply: |req, cfg| {
        let slot_free = crate::urp::cache_breakpoint::anthropic_breakpoint_count(req) < 4;
        cfg.apply_request_marker(
            &mut req.extra_body,
            &mut req.context.anthropic_request_cache_owned,
            slot_free,
        );
    }
}
