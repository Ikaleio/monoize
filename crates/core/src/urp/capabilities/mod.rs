mod builtin;
mod chat_wire;
mod discovery;
mod normalize;
mod resolve;
mod rules;
mod wire_quirks;

pub(crate) use builtin::COMMON_REASONING_EFFORTS;
pub use builtin::{builtin_capability_rules, builtin_protocol_baseline};
pub use chat_wire::ChatWirePath;
pub(crate) use chat_wire::{ChatWirePaths, merge_chat_json};
pub use normalize::{ParsedModelId, normalize_and_parse};
pub use resolve::{CapabilityCatalog, CapabilityResolution};
pub use rules::{
    CapabilityPatch, DisabledThinkingWire, MaxTokensField, ModelAliasRule, ModelCapabilityRule,
    ReasoningStyle, ResolvedModelCapabilities, RuleMatcher, SamplingConstraints,
};
pub(crate) use wire_quirks::validate_tool_name_aliases;
pub use wire_quirks::{
    CustomToolsLowering, EffortModelSuffixRule, ScopedCapabilityOverride, SystemRoleWire,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::urp::Protocol::Messages;

    #[test]
    fn scoped_budget_values_keep_legacy_semantics_without_relaxing_catalog_or_alias_checks() {
        let mut entry: ScopedCapabilityOverride = serde_json::from_value(serde_json::json!({
            "reasoning_style": "budget",
            "effort_budgets": {"minimal": 512, "low": 0, "medium": 1024, "high": 42, "xhigh": 4096, "max": 8192}
        })).unwrap();
        assert_eq!(entry.validate(), Ok(()));
        assert_eq!(entry.patch.validate().unwrap_err().0, "effort_budgets");
        entry.patch.tool_name_aliases = Some([("a".to_owned(), "a".to_owned())].into());
        assert_eq!(entry.validate().unwrap_err().0, "tool_name_aliases");
    }

    #[test]
    fn capabilities_normalization_fallback_and_override() {
        let builtin = CapabilityCatalog::builtin();
        let expected = builtin.resolve(Some(Messages), None, "claude-opus-5.5", None);
        for name in [
            "claude-opus-5-5",
            "anthropic/claude-opus-5.5-20260601",
            "  CLAUDE-5-5-OPUS  ",
            "us.anthropic.claude-opus-5-5-20260601-v1:0",
        ] {
            let actual = builtin.resolve(Some(Messages), None, name, None);
            assert_eq!(actual.parsed.canonical, expected.parsed.canonical, "{name}");
            assert_eq!(actual.parsed.family, expected.parsed.family, "{name}");
            assert_eq!(actual.parsed.version, expected.parsed.version, "{name}");
            assert_eq!(actual.matched_rule_ids, expected.matched_rule_ids, "{name}");
            assert_eq!(actual.capabilities, expected.capabilities, "{name}");
        }

        let family = RuleMatcher {
            family: Some("widget".into()),
            ..Default::default()
        };
        let rules = [
            ("z-family", family.clone(), 1_000),
            (
                "a-range",
                RuleMatcher {
                    min_version: Some((2, 3)),
                    max_version_exclusive: Some((3, 0)),
                    ..family
                },
                2_000,
            ),
        ]
        .map(|(id, matcher, limit)| ModelCapabilityRule {
            id: id.into(),
            enabled: true,
            priority: 0,
            matcher,
            patch: CapabilityPatch {
                default_max_tokens: Some(limit),
                ..Default::default()
            },
            description: None,
        });
        let catalog = CapabilityCatalog::with_overrides(rules.into(), Vec::new());
        let channel_override = CapabilityPatch {
            supports_explicit_cache_breakpoints: Some(false),
            ..Default::default()
        };
        for (name, limit, matched) in [
            ("widget-preview", 1_000, &["z-family"][..]),
            ("widget-2.2", 1_000, &["z-family"]),
            ("widget-2.3", 2_000, &["z-family", "a-range"]),
            ("widget-3", 1_000, &["z-family"]),
            ("unrelated", 128_000, &[]),
        ] {
            let res = catalog.resolve(Some(Messages), None, name, Some(&channel_override));
            assert_eq!(res.matched_rule_ids, matched, "{name}");
            assert_eq!(res.capabilities.default_max_tokens, Some(limit), "{name}");
            assert!(!res.capabilities.supports_explicit_cache_breakpoints);
        }

        let id = "builtin:messages:claude-sonnet-5.5";
        let model = "claude-sonnet-5-5";
        assert_eq!(
            builtin
                .resolve(Some(Messages), None, model, None)
                .capabilities
                .disabled_thinking_wire,
            DisabledThinkingWire::BetweenTools
        );
        for (enabled, wire) in [
            (true, DisabledThinkingWire::Disabled),
            (false, DisabledThinkingWire::Omit),
        ] {
            let row = ModelCapabilityRule {
                id: id.into(),
                enabled,
                priority: 20,
                matcher: RuleMatcher {
                    protocol: Some(Messages),
                    exact_model: Some("claude-sonnet-5.5".into()),
                    ..Default::default()
                },
                patch: CapabilityPatch {
                    disabled_thinking_wire: Some(DisabledThinkingWire::Disabled),
                    ..Default::default()
                },
                description: None,
            };
            let res = CapabilityCatalog::with_overrides(vec![row], Vec::new()).resolve(
                Some(Messages),
                None,
                model,
                None,
            );
            assert_eq!(res.capabilities.disabled_thinking_wire, wire);
            assert_eq!(
                res.matched_rule_ids.iter().filter(|m| *m == id).count(),
                usize::from(enabled)
            );
        }
    }

    #[test]
    fn aliases_stop_at_cycles_and_after_four_steps() {
        let aliases = [
            ("z", 0, "loop-a", "other"),
            ("a", 0, "loop-?", "loop-b"),
            ("b", -1, "loop-b", "loop-a"),
            ("c", 0, "first", "second"),
            ("d", 0, "second", "third"),
            ("e", 0, "third", "fourth"),
            ("f", 0, "fourth", "fifth"),
            ("g", 0, "fifth", "sixth"),
        ]
        .map(|(id, priority, pattern, target_model)| ModelAliasRule {
            id: id.into(),
            enabled: true,
            priority,
            pattern: pattern.into(),
            target_model: target_model.into(),
            description: None,
        });
        for (input, expected) in [
            ("loop-a", "loop-a"),
            ("loop-b", "loop-b"),
            ("first", "fifth"),
        ] {
            assert_eq!(normalize_and_parse(input, &aliases).canonical, expected);
        }
    }

    #[test]
    fn channel_overrides_layer_on_the_requested_model() {
        use crate::monoize_routing::{MonoizeChannel, MonoizeProviderType};
        use crate::urp::Protocol;
        use serde_json::json;

        let channel: MonoizeChannel = serde_json::from_value(json!({
            "id": "channel", "name": "test", "provider_type": "chat_completion",
            "base_url": "https://example.test", "api_key": "test", "chat_dialect": "openai",
            "model_overrides": [
                {"capabilities": {"stream_options_include_usage": false}},
                {"pattern": "claude-opus-*", "api_type": "messages", "capabilities": {"default_max_tokens": 64000}}
            ]
        })).unwrap();
        let catalog = CapabilityCatalog::builtin();
        for (logical_model, provider_type, protocol, expected_dialect, limit) in [
            (
                "claude-opus-5.5",
                MonoizeProviderType::Messages,
                Messages,
                None,
                Some(64_000),
            ),
            (
                "unrelated-chat-model",
                MonoizeProviderType::ChatCompletion,
                Protocol::ChatCompletion,
                Some(crate::urp::ChatDialect::OpenAi),
                None,
            ),
        ] {
            let (actual_type, dialect, _) = channel.effective_api_type(logical_model);
            assert_eq!((actual_type, dialect), (provider_type, expected_dialect));
            let patch = channel.model_capability_patch(logical_model).unwrap();
            assert_eq!(patch.default_max_tokens, limit);
            let capabilities = catalog
                .resolve(Some(protocol), dialect, logical_model, Some(&patch))
                .capabilities;
            assert!(!capabilities.stream_options_include_usage);
            if let Some(limit) = limit {
                assert_eq!(capabilities.default_max_tokens, Some(limit));
            } else {
                let mut baseline = catalog
                    .resolve(Some(protocol), dialect, logical_model, None)
                    .capabilities;
                baseline.stream_options_include_usage = false;
                assert_eq!(capabilities, baseline);
            }
        }
    }
}
