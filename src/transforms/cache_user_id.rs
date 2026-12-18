use crate::transforms::{ApplyContext, Phase, Transform, TransformEntry, TransformError, UrpData};
use async_trait::async_trait;
use serde_json::json;

pub struct CacheUserIdTransform;

/// When cache fields exist in the request but no user_id is set,
/// auto-fill metadata.user_id (Anthropic) and req.user (OpenAI)
/// with the Monoize username provided by the typed request context.
#[async_trait]
impl Transform for CacheUserIdTransform {
    fn type_id(&self) -> &'static str {
        "cache_user_id"
    }

    fn display_name(&self) -> crate::transforms::LocalizedText {
        &[
            ("en", "Auto-cache: user identity"),
            ("zh", "自动缓存：用户标识"),
        ]
    }

    fn display_description(&self) -> crate::transforms::LocalizedText {
        &[
            (
                "en",
                "Injects the Monoize username into Anthropic metadata.user_id and the OpenAI user field to improve provider cache affinity; never overwrites existing values.",
            ),
            (
                "zh",
                "将 Monoize 用户名注入 Anthropic metadata.user_id 与 OpenAI user 字段以提升缓存亲和性；不会覆盖已有值。",
            ),
        ]
    }

    fn supported_phases(&self) -> &'static [Phase] {
        &[Phase::Request]
    }

    async fn apply(&self, data: UrpData<'_>, _ctx: ApplyContext<'_>) -> Result<(), TransformError> {
        let UrpData::Request(req) = data else {
            return Ok(());
        };

        let username = match req.context.username.as_deref() {
            Some(u) => u.to_string(),
            None => return Ok(()),
        };

        if crate::urp::cache_breakpoint::anthropic_breakpoint_count(req) == 0 {
            return Ok(());
        }

        // Anthropic: set metadata.user_id if not already present
        let metadata = req
            .extra_body
            .entry("metadata".to_string())
            .or_insert_with(|| json!({}));
        if let Some(obj) = metadata.as_object_mut() {
            obj.entry("user_id".to_string())
                .or_insert_with(|| json!(username));
        }

        // OpenAI: set req.user if not already present
        if req.user.is_none() {
            req.user = Some(username);
        }

        Ok(())
    }
}

inventory::submit!(TransformEntry {
    factory: || Box::new(CacheUserIdTransform),
});
