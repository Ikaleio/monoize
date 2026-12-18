//! Shared `ttl` config and marker ownership for the Anthropic `cache_*` transforms
//! (`spec/auto-cache-transforms.spec.md` DEF-11 through DEF-15).

use crate::transforms::{TransformConfig, TransformError, parse_json_config};
use crate::urp::{CacheBreakpoint, UrpRequest};
use serde::Deserialize;
use serde_json::{Value, json};
use std::any::Any;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, Default, Deserialize)]
enum CacheTtl {
    #[default]
    #[serde(rename = "5m")]
    FiveMinutes,
    #[serde(rename = "1h")]
    OneHour,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct CacheConfig {
    ttl: CacheTtl,
}

/// The DEF-3 Anthropic cache slot count.
pub(super) fn anthropic_slot_count(req: &UrpRequest) -> usize {
    crate::urp::cache_breakpoint::anthropic_breakpoint_count(req)
        + usize::from(req.extra_body.contains_key("cache_control"))
}

impl TransformConfig for CacheConfig {
    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl CacheConfig {
    pub(super) fn schema() -> Value {
        json!({
            "type": "object",
            "properties": {
                "ttl": {
                    "type": "string",
                    "enum": ["5m", "1h"],
                    "default": "5m"
                }
            },
            "additionalProperties": false
        })
    }

    pub(super) fn parse(raw: Value) -> Result<Box<dyn TransformConfig>, TransformError> {
        parse_json_config::<Self>(raw)
    }

    /// Applies this rule's marker to a typed target (DEF-15). A marker inserted by an earlier
    /// Monoize rule is retuned, so later scopes (API key after Provider) win; a client marker is
    /// left untouched. `slot_free` gates only the creation of a new breakpoint.
    pub(super) fn apply_breakpoint(&self, slot: &mut Option<CacheBreakpoint>, slot_free: bool) {
        match slot {
            Some(marker) if marker.anthropic_rule => *marker = self.breakpoint(),
            Some(_) => {}
            None if slot_free => *slot = Some(self.breakpoint()),
            None => {}
        }
    }

    /// The same rule for the top-level automatic-caching control, which stays a request field.
    pub(super) fn apply_request_marker(
        &self,
        extra_body: &mut HashMap<String, Value>,
        owned: &mut bool,
        slot_free: bool,
    ) {
        match extra_body.get_mut("cache_control") {
            Some(marker) if *owned => *marker = self.cache_control(),
            Some(_) => {}
            None if slot_free => {
                extra_body.insert("cache_control".to_string(), self.cache_control());
                *owned = true;
            }
            None => {}
        }
    }

    /// `5m` omits `ttl` because Anthropic defaults to a 5-minute TTL, which keeps the wire
    /// format of older rules.
    fn breakpoint(&self) -> CacheBreakpoint {
        CacheBreakpoint::anthropic(match self.ttl {
            CacheTtl::FiveMinutes => None,
            CacheTtl::OneHour => Some("1h"),
        })
    }

    fn cache_control(&self) -> Value {
        match self.ttl {
            CacheTtl::FiveMinutes => json!({"type": "ephemeral"}),
            CacheTtl::OneHour => json!({"type": "ephemeral", "ttl": "1h"}),
        }
    }
}

macro_rules! impl_anthropic_cache_transform {
    (
        $(#[$meta:meta])*
        struct $ty:ident;
        type_id: $type_id:literal,
        display_name: $display_name:expr,
        display_description: $display_description:expr,
        $(supports_target: |$target:ident| $supports_target:expr,)?
        apply: |$req:ident, $cfg:ident| { $($body:tt)* }
    ) => {
        $(#[$meta])*
        pub struct $ty;

        #[async_trait::async_trait]
        impl crate::transforms::Transform for $ty {
            fn type_id(&self) -> &'static str {
                $type_id
            }

            fn display_name(&self) -> crate::transforms::LocalizedText {
                $display_name
            }

            fn display_description(&self) -> crate::transforms::LocalizedText {
                $display_description
            }

            fn supported_phases(&self) -> &'static [crate::transforms::Phase] {
                &[crate::transforms::Phase::Request]
            }

            $(
                fn supports_target(&self, $target: crate::transforms::TransformTarget) -> bool {
                    $supports_target
                }
            )?

            fn config_schema(&self) -> serde_json::Value {
                crate::transforms::anthropic_cache::CacheConfig::schema()
            }

            fn parse_config(
                &self,
                raw: serde_json::Value,
            ) -> Result<Box<dyn crate::transforms::TransformConfig>, crate::transforms::TransformError> {
                crate::transforms::anthropic_cache::CacheConfig::parse(raw)
            }

            async fn apply(
                &self,
                data: crate::transforms::UrpData<'_>,
                ctx: crate::transforms::ApplyContext<'_>,
            ) -> Result<(), crate::transforms::TransformError> {
                let crate::transforms::UrpData::Request($req) = data else {
                    return Ok(());
                };
                let $cfg = ctx.config::<crate::transforms::anthropic_cache::CacheConfig>()?;
                $($body)*
                Ok(())
            }
        }

        inventory::submit!(crate::transforms::TransformEntry {
            factory: || Box::new($ty),
        });
    };
}

pub(super) use impl_anthropic_cache_transform;
