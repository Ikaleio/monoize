use super::{
    CapabilityPatch, DisabledThinkingWire, MaxTokensField, ModelCapabilityRule, ReasoningStyle,
    ResolvedModelCapabilities, RuleMatcher, SamplingConstraints,
};
use crate::urp::{ChatDialect, Effort, Protocol};

use Effort::{High, Low, Max, Medium, Minimal, XHigh};

const GEMINI_LEVELS: &[Effort] = &[Minimal, Low, Medium, High, XHigh, Max];
const CLAUDE_EFFORTS: &[Effort] = &[Low, Medium, High, Max];
const CLAUDE_EXTENDED_EFFORTS: &[Effort] = &[Low, Medium, High, XHigh, Max];
pub(crate) const COMMON_REASONING_EFFORTS: &[Effort] = &[Low, Medium, High, XHigh, Max];

pub fn builtin_capability_rules() -> Vec<ModelCapabilityRule> {
    let mut rules = Vec::new();
    messages_rules(&mut rules);
    gemini_rules(&mut rules);
    responses_rules(&mut rules);

    for (protocol, dialect) in [
        (Protocol::ChatCompletion, Some(ChatDialect::OpenAi)),
        (Protocol::Responses, None),
    ] {
        rules.push(rule(
            protocol,
            "gpt-5.6-explicit-cache",
            0,
            RuleMatcher {
                chat_dialect: dialect,
                family: Some("gpt".into()),
                min_version: Some((5, 6)),
                ..Default::default()
            },
            CapabilityPatch {
                supports_explicit_cache_breakpoints: Some(true),
                ..Default::default()
            },
        ));
    }
    for (name, matcher) in [
        (
            "gpt-image-tool-model",
            RuleMatcher {
                glob_pattern: Some("gpt-image-*".into()),
                ..Default::default()
            },
        ),
        (
            "chatgpt-image-tool-model",
            RuleMatcher {
                exact_model: Some("chatgpt-image-latest".into()),
                ..Default::default()
            },
        ),
    ] {
        rules.push(rule(
            Protocol::Responses,
            name,
            0,
            matcher,
            CapabilityPatch {
                responses_image_tool_model_passthrough: Some(true),
                ..Default::default()
            },
        ));
    }
    rules.push(rule(
        Protocol::Responses,
        "default-image-tool-model",
        0,
        RuleMatcher::default(),
        CapabilityPatch {
            responses_default_image_tool_model: Some("gpt-image-2.6-sunburst".into()),
            ..Default::default()
        },
    ));
    rules
}

fn rule(
    protocol: Protocol,
    name: &str,
    priority: i32,
    mut matcher: RuleMatcher,
    patch: CapabilityPatch,
) -> ModelCapabilityRule {
    matcher.protocol = Some(protocol);
    ModelCapabilityRule {
        id: format!("builtin:{}:{name}", protocol.as_str()),
        enabled: true,
        priority,
        matcher,
        patch,
        description: None,
    }
}

fn responses_rules(rules: &mut Vec<ModelCapabilityRule>) {
    let mut add = |name, priority, matcher, patch| {
        rules.push(rule(Protocol::Responses, name, priority, matcher, patch));
    };
    let gpt = |version| RuleMatcher {
        family: Some("gpt".into()),
        min_version: Some(version),
        ..Default::default()
    };
    for (version, name, efforts) in [
        ((5, 0), "gpt-5", &[Minimal, Low, Medium, High][..]),
        ((5, 1), "gpt-5.1", &[Effort::None, Low, Medium, High]),
        ((5, 2), "gpt-5.2", &[Effort::None, Low, Medium, High, XHigh]),
        (
            (5, 6),
            "gpt-5.6",
            &[Effort::None, Low, Medium, High, XHigh, Max],
        ),
    ] {
        add(
            name,
            version.1 as i32,
            gpt(version),
            CapabilityPatch {
                supported_efforts: Some(efforts.to_vec()),
                ..Default::default()
            },
        );
    }
    add(
        "gpt-5.4-tools",
        0,
        gpt((5, 4)),
        CapabilityPatch {
            supports_tool_search: Some(true),
            supports_priority: Some(true),
            ..Default::default()
        },
    );
    add(
        "daybreak-tools",
        0,
        RuleMatcher {
            glob_pattern: Some("gpt-daybreak-*-latest".into()),
            ..Default::default()
        },
        CapabilityPatch {
            supports_tool_search: Some(true),
            ..Default::default()
        },
    );
    for (pattern, levels) in [
        ("gpt-5.4-pro*", &[Medium, High, XHigh][..]),
        ("gpt-5.5-pro*", &[Medium, High, XHigh]),
        ("gpt-6*astra*", COMMON_REASONING_EFFORTS),
    ] {
        add(
            pattern,
            10,
            RuleMatcher {
                glob_pattern: Some(pattern.into()),
                ..Default::default()
            },
            CapabilityPatch {
                supported_efforts: Some(levels.to_vec()),
                ..Default::default()
            },
        );
    }
}

fn messages_rules(rules: &mut Vec<ModelCapabilityRule>) {
    let mut add = |name: &str, priority, matcher, patch| {
        rules.push(rule(Protocol::Messages, name, priority, matcher, patch));
    };
    add(
        "claude-adaptive",
        0,
        RuleMatcher {
            glob_pattern: Some("*claude*".into()),
            ..Default::default()
        },
        CapabilityPatch {
            reasoning_style: Some(ReasoningStyle::AdaptiveEffort),
            supported_efforts: Some(CLAUDE_EFFORTS.to_vec()),
            ..Default::default()
        },
    );
    let restricted_sampling = SamplingConstraints {
        allow_temperature: Some(false),
        allow_top_p: Some(false),
        allow_top_k: Some(false),
        thinking_top_p_min: Some(0.99),
        thinking_top_p_max: Some(0.99),
        ..Default::default()
    };
    for (family, xhigh_min, token_limits) in [
        (
            "claude-opus",
            (4, 7),
            &[
                ((0, 0), 4_096),
                ((4, 0), 32_000),
                ((4, 5), 64_000),
                ((4, 6), 128_000),
            ][..],
        ),
        (
            "claude-sonnet",
            (5, 0),
            &[
                ((0, 0), 4_096),
                ((3, 5), 8_192),
                ((3, 7), 64_000),
                ((4, 6), 128_000),
            ],
        ),
        (
            "claude-haiku",
            (5, 5),
            &[
                ((0, 0), 4_096),
                ((3, 5), 8_192),
                ((4, 0), 64_000),
                ((5, 5), 128_000),
            ],
        ),
    ] {
        let family_match = RuleMatcher {
            family: Some(family.into()),
            ..Default::default()
        };
        add(
            &format!("{family}-legacy"),
            10,
            RuleMatcher {
                max_version_exclusive: Some((4, 6)),
                ..family_match.clone()
            },
            CapabilityPatch {
                reasoning_style: Some(ReasoningStyle::Budget),
                supported_efforts: Some(Vec::new()),
                ..Default::default()
            },
        );
        add(
            &format!("{family}-xhigh"),
            10,
            RuleMatcher {
                min_version: Some(xhigh_min),
                ..family_match.clone()
            },
            CapabilityPatch {
                supported_efforts: Some(CLAUDE_EXTENDED_EFFORTS.to_vec()),
                sampling: Some(restricted_sampling),
                ..Default::default()
            },
        );
        for (i, &((major, minor), limit)) in token_limits.iter().enumerate() {
            add(
                &format!("{family}-{major}.{minor}-max-tokens"),
                0,
                RuleMatcher {
                    min_version: Some((major, minor)),
                    max_version_exclusive: token_limits.get(i + 1).map(|(version, _)| *version),
                    ..family_match.clone()
                },
                CapabilityPatch {
                    default_max_tokens: Some(limit),
                    ..Default::default()
                },
            );
        }
    }
    for family in [
        "claude-opus",
        "claude-sonnet",
        "claude-fable",
        "claude-mythos",
    ] {
        let always_on_since = if matches!(family, "claude-fable" | "claude-mythos") {
            None
        } else {
            Some((5, 5))
        };
        let matcher = RuleMatcher {
            family: Some(family.into()),
            ..Default::default()
        };
        add(
            &format!("{family}-always-on"),
            10,
            RuleMatcher {
                min_version: always_on_since,
                ..matcher.clone()
            },
            CapabilityPatch {
                disabled_thinking_wire: Some(DisabledThinkingWire::Omit),
                sampling: always_on_since.is_none().then_some(restricted_sampling),
                ..Default::default()
            },
        );
        add(
            &format!("{family}-adaptive-tool-choice"),
            10,
            RuleMatcher {
                min_version: Some(always_on_since.unwrap_or((5, 1))),
                ..matcher.clone()
            },
            CapabilityPatch {
                rejects_forced_tool_choice_with_adaptive: Some(true),
                ..Default::default()
            },
        );
        if always_on_since.is_none() {
            add(
                &format!("{family}-xhigh"),
                10,
                RuleMatcher {
                    excluded_tags: if family == "claude-mythos" {
                        vec!["preview".into()]
                    } else {
                        Vec::new()
                    },
                    ..matcher
                },
                CapabilityPatch {
                    supported_efforts: Some(CLAUDE_EXTENDED_EFFORTS.to_vec()),
                    ..Default::default()
                },
            );
        }
    }
    add(
        "claude-sonnet-5.5",
        20,
        RuleMatcher {
            family: Some("claude-sonnet".into()),
            min_version: Some((5, 5)),
            max_version_exclusive: Some((5, 6)),
            ..Default::default()
        },
        CapabilityPatch {
            disabled_thinking_wire: Some(DisabledThinkingWire::BetweenTools),
            ..Default::default()
        },
    );
}

fn gemini_rules(rules: &mut Vec<ModelCapabilityRule>) {
    let mut add = |name, priority, matcher, patch| {
        rules.push(rule(Protocol::Gemini, name, priority, matcher, patch));
    };
    let matcher = |pattern: &str, min_version, max_version_exclusive| RuleMatcher {
        glob_pattern: Some(pattern.into()),
        min_version,
        max_version_exclusive,
        ..Default::default()
    };
    for (pattern, levels) in [
        ("gemini-3-pro*", &[Low, High][..]),
        ("gemini-3.1-pro*", &[Low, Medium, High]),
        ("gemini-3*flash*", &[Minimal, Low, Medium, High]),
        ("gemini-3.8-flash*", &[Low, Medium, High]),
        ("gemini-3.1-flash-lite-image*", &[Minimal, High]),
        ("gemini-4-carbon*", &[Low, Medium, High]),
        ("gemini-4-neon*", &[Low, Medium, High, XHigh]),
        ("gemini-4-hydrogen*", &[Low, Medium, High, XHigh]),
        ("gemini-helium*", &[Minimal, Low, Medium, High, XHigh]),
        ("gemini-nano-banana-*", &[Minimal, Medium, High]),
    ] {
        add(
            pattern,
            0,
            matcher(pattern, None, None),
            CapabilityPatch {
                supported_efforts: Some(levels.to_vec()),
                disabled_thinking_wire: Some(DisabledThinkingWire::Omit),
                ..Default::default()
            },
        );
    }
    for (pattern, min, max) in [
        ("gemini-2.5-flash*", 0, 24576),
        ("gemini-2.5-pro*", 128, 32768),
    ] {
        add(
            pattern,
            0,
            matcher(pattern, None, None),
            CapabilityPatch {
                reasoning_style: Some(ReasoningStyle::Budget),
                supported_efforts: Some(Vec::new()),
                budget_can_disable: Some(min == 0),
                budget_min: Some(min),
                budget_max: Some(max),
                ..Default::default()
            },
        );
    }
    for (name, matcher) in [
        ("legacy-media", matcher("gemini-*", None, Some((3, 0)))),
        ("gemma-media", matcher("gemma*", None, None)),
        ("learnlm-media", matcher("learnlm*", None, None)),
        ("robotics-er-1", matcher("*robotics-er-1*", None, None)),
    ] {
        add(
            name,
            0,
            matcher,
            CapabilityPatch {
                requires_call_signatures: Some(false),
                supports_media_resolution: Some(false),
                ..Default::default()
            },
        );
    }

    let standard_sizes = || ["1K", "2K", "4K"].map(str::to_owned).into();
    for (name, pattern, extended_ratios) in [
        ("image-output", "*image*", false),
        ("nano-banana-image", "*nano-banana*", true),
    ] {
        add(
            name,
            0,
            matcher(pattern, None, None),
            CapabilityPatch {
                image_output: Some(true),
                image_sizes: Some(standard_sizes()),
                extended_image_ratios: extended_ratios.then_some(true),
                ..Default::default()
            },
        );
    }
    add(
        "flash-image-sizes",
        10,
        matcher("*flash-image*", None, None),
        CapabilityPatch {
            image_sizes: Some(["512", "1K", "2K", "4K"].map(str::to_owned).into()),
            extended_image_ratios: Some(true),
            ..Default::default()
        },
    );
    add(
        "flash-lite-image-sizes",
        20,
        matcher("*flash-lite-image*", None, None),
        CapabilityPatch {
            image_sizes: Some(Vec::new()),
            ..Default::default()
        },
    );
    add(
        "2.x-image-sizes",
        30,
        matcher("gemini-*image*", Some((2, 0)), Some((3, 0))),
        CapabilityPatch {
            image_sizes: Some(Vec::new()),
            extended_image_ratios: Some(false),
            ..Default::default()
        },
    );
}

/// What a protocol can do before any rule for a model. `None` stands for another Monoize, which
/// adapts the request itself.
pub fn builtin_protocol_baseline(
    protocol: Option<Protocol>,
    dialect: Option<ChatDialect>,
) -> ResolvedModelCapabilities {
    let (mut caps, efforts) = protocol_baseline(protocol, dialect);
    caps.supported_efforts = efforts.to_vec();
    caps
}

pub(super) fn protocol_baseline(
    protocol: Option<Protocol>,
    dialect: Option<ChatDialect>,
) -> (ResolvedModelCapabilities, &'static [Effort]) {
    let mut caps = ResolvedModelCapabilities {
        declared: Default::default(),
        reasoning_style: ReasoningStyle::Unsupported,
        supported_efforts: Vec::new(),
        disabled_thinking_wire: DisabledThinkingWire::Disabled,
        budget_min: None,
        budget_max: None,
        budget_can_disable: false,
        effort_budgets: None,
        sampling: SamplingConstraints::default(),
        rejects_forced_tool_choice_with_adaptive: false,
        default_max_tokens: None,
        supports_explicit_cache_breakpoints: false,
        supports_tool_search: false,
        supports_priority: false,
        requires_call_signatures: false,
        supports_media_resolution: false,
        image_output: false,
        image_sizes: Vec::new(),
        extended_image_ratios: false,
        responses_image_tool_model_passthrough: false,
        responses_default_image_tool_model: None,
        stream_options_include_usage: true,
        max_tokens_field: MaxTokensField::MaxCompletionTokens,
        chat_reasoning_details: false,
        chat_reasoning_path: None,
        chat_reasoning_summary_path: None,
        chat_encrypted_reasoning_path: None,
        chat_tool_call_signature_path: None,
        chat_reasoning_summary_request: None,
        system_role_wire: None,
        merge_consecutive_roles: false,
        append_empty_user: None,
        strip_orphaned_tool_calls: false,
        effort_model_suffixes: None,
        custom_tools_lowering: None,
        tool_name_aliases: None,
        force_upstream_stream: None,
        chat_think_xml_tag: None,
        chat_think_xml_encode: false,
        extract_markdown_images: false,
    };
    match protocol {
        None => {
            caps.supports_explicit_cache_breakpoints = true;
            return (caps, COMMON_REASONING_EFFORTS);
        }
        Some(Protocol::Messages) => {
            caps.reasoning_style = ReasoningStyle::Budget;
            caps.budget_min = Some(1024);
            caps.budget_can_disable = true;
            caps.default_max_tokens = Some(128_000);
            caps.supports_explicit_cache_breakpoints = true;
            caps.sampling = SamplingConstraints {
                thinking_temperature: Some(1.0),
                thinking_allow_top_k: Some(false),
                thinking_top_p_min: Some(0.95),
                thinking_top_p_max: Some(1.0),
                ..Default::default()
            };
        }
        Some(Protocol::Gemini) => {
            caps.reasoning_style = ReasoningStyle::Effort;
            caps.requires_call_signatures = true;
            caps.supports_media_resolution = true;
            return (caps, GEMINI_LEVELS);
        }
        Some(Protocol::Responses) => {
            caps.reasoning_style = ReasoningStyle::Effort;
            return (caps, COMMON_REASONING_EFFORTS);
        }
        Some(Protocol::ChatCompletion) => {
            caps.reasoning_style = ReasoningStyle::Effort;
            match dialect.unwrap_or(ChatDialect::Generic) {
                ChatDialect::OpenAi => {}
                ChatDialect::DeepSeek => caps.max_tokens_field = MaxTokensField::MaxTokens,
                ChatDialect::OpenRouter | ChatDialect::Vercel => {
                    caps.max_tokens_field = MaxTokensField::MaxTokens;
                    caps.chat_reasoning_details = true;
                    caps.supports_explicit_cache_breakpoints = true;
                }
                ChatDialect::Generic => {
                    caps.chat_reasoning_details = true;
                    caps.supports_explicit_cache_breakpoints = true;
                }
            }
            return (caps, COMMON_REASONING_EFFORTS);
        }
        _ => {}
    }
    (caps, &[])
}
