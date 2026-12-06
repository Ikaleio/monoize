mod builtin;
mod normalize;
mod resolve;
mod rules;

pub use builtin::{builtin_capability_rules, builtin_protocol_baseline};
pub use normalize::{ParsedModelId, normalize_and_parse};
pub use resolve::{CapabilityCatalog, CapabilityResolution};
pub use rules::{
    CapabilityPatch, DialectCapabilitiesOverride, DisabledThinkingWire, MaxTokensField,
    ModelAliasRule, ModelCapabilityRule, ReasoningStyle, ResolvedModelCapabilities, RuleMatcher,
    SamplingConstraints,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::urp::ProviderProtocol::Messages;

    #[test]
    fn capabilities_normalization_fallback_override_and_alias_cycles() {
        let builtin = CapabilityCatalog::builtin();
        let expected = builtin.resolve(Messages, None, "claude-opus-5.5", None);
        for name in [
            "claude-opus-5-5",
            "anthropic/claude-opus-5.5-20260601",
            "  CLAUDE-5-5-OPUS  ",
            "us.anthropic.claude-opus-5-5-20260601-v1:0",
        ] {
            let actual = builtin.resolve(Messages, None, name, None);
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
        let channel_override = DialectCapabilitiesOverride {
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
            let res = catalog.resolve(Messages, None, name, Some(&channel_override));
            assert_eq!(res.matched_rule_ids, matched, "{name}");
            assert_eq!(res.capabilities.default_max_tokens, Some(limit), "{name}");
            assert!(!res.capabilities.supports_explicit_cache_breakpoints);
        }

        let id = "builtin:messages:claude-sonnet-5.5";
        let model = "claude-sonnet-5-5";
        assert_eq!(
            builtin
                .resolve(Messages, None, model, None)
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
            let res = CapabilityCatalog::with_overrides(vec![row], Vec::new())
                .resolve(Messages, None, model, None);
            assert_eq!(res.capabilities.disabled_thinking_wire, wire);
            assert_eq!(
                res.matched_rule_ids.iter().filter(|m| *m == id).count(),
                usize::from(enabled)
            );
        }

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
}
