use super::{
    CapabilityPatch, DisabledThinkingWire, MaxTokensField, ModelCapabilityRule, ReasoningStyle,
    ResolvedModelCapabilities, RuleMatcher, SamplingConstraints,
};
use crate::urp::{ProviderProtocol, ReasoningEffort, encode::openai_chat::ChatDialect};

use ReasoningEffort::{High, Low, Max, Medium, Minimal, XHigh};

const GEMINI_LEVELS: &[ReasoningEffort] = &[Minimal, Low, Medium, High];
const GEMINI_DEFAULT_LEVELS: &[ReasoningEffort] = &[Low, Medium, High];
const CLAUDE_EFFORTS: &[ReasoningEffort] = &[Low, Medium, High, Max];
const CLAUDE_EXTENDED_EFFORTS: &[ReasoningEffort] = &[Low, Medium, High, XHigh, Max];
pub(crate) const COMMON_REASONING_EFFORTS: &[ReasoningEffort] = &[Low, Medium, High, XHigh, Max];

pub fn builtin_capability_rules() -> Vec<ModelCapabilityRule> {
    let mut rules = Vec::new();
    messages_rules(&mut rules);
    gemini_rules(&mut rules);

    for (protocol, dialect) in [
        (ProviderProtocol::ChatCompletion, Some(ChatDialect::OpenAi)),
        (ProviderProtocol::Responses, None),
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
            ProviderProtocol::Responses,
            name,
            0,
            matcher,
            CapabilityPatch {
                responses_image_tool_model_passthrough: Some(true),
                ..Default::default()
            },
        ));
    }
    rules
}

fn rule(
    protocol: ProviderProtocol,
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

fn messages_rules(rules: &mut Vec<ModelCapabilityRule>) {
    let mut add = |name: &str, priority, matcher, patch| {
        rules.push(rule(
            ProviderProtocol::Messages,
            name,
            priority,
            matcher,
            patch,
        ));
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
        rules.push(rule(
            ProviderProtocol::Gemini,
            name,
            priority,
            matcher,
            patch,
        ));
    };
    let unsupported = CapabilityPatch {
        reasoning_style: Some(ReasoningStyle::Unsupported),
        supported_efforts: Some(Vec::new()),
        requires_call_signatures: Some(false),
        supports_media_resolution: Some(false),
        ..Default::default()
    };
    let budget = |min, max, can_disable| CapabilityPatch {
        reasoning_style: Some(ReasoningStyle::Budget),
        supported_efforts: Some(Vec::new()),
        budget_min: Some(min),
        budget_max: Some(max),
        budget_can_disable: Some(can_disable),
        requires_call_signatures: Some(false),
        supports_media_resolution: Some(false),
        ..Default::default()
    };
    let levels = |efforts: &[ReasoningEffort]| CapabilityPatch {
        reasoning_style: Some(ReasoningStyle::Effort),
        supported_efforts: Some(efforts.to_vec()),
        requires_call_signatures: Some(true),
        supports_media_resolution: Some(true),
        ..Default::default()
    };
    let matcher = |pattern: &str, min_version, max_version_exclusive| RuleMatcher {
        glob_pattern: Some(pattern.into()),
        min_version,
        max_version_exclusive,
        ..Default::default()
    };
    add(
        "before-2.5",
        0,
        matcher("gemini-*", None, Some((2, 5))),
        unsupported.clone(),
    );
    for (name, pattern, priority, min, max, can_disable) in [
        ("2.5-budget", "gemini-*", 0, 0, 24576, true),
        (
            "2.5-flash-lite",
            "gemini-*flash-lite*",
            10,
            512,
            24576,
            true,
        ),
        ("2.5-pro", "gemini-*pro*", 20, 128, 32768, false),
    ] {
        add(
            name,
            priority,
            RuleMatcher {
                excluded_tags: ["image", "nano-banana"].map(str::to_owned).into(),
                ..matcher(pattern, Some((2, 5)), Some((3, 0)))
            },
            budget(min, max, can_disable),
        );
    }
    add(
        "2.5-image-no-thinking",
        0,
        RuleMatcher {
            required_tags: vec!["image".into()],
            ..matcher("gemini-*", Some((2, 5)), Some((3, 0)))
        },
        unsupported.clone(),
    );
    add(
        "3-levels",
        0,
        matcher("gemini-*", Some((3, 0)), Some((4, 0))),
        levels(GEMINI_LEVELS),
    );
    add(
        "3-pro-levels",
        10,
        matcher("gemini-*pro*", Some((3, 0)), Some((4, 0))),
        levels(GEMINI_DEFAULT_LEVELS),
    );
    add(
        "3.8-levels",
        10,
        matcher("gemini-*", Some((3, 8)), Some((3, 9))),
        levels(GEMINI_DEFAULT_LEVELS),
    );
    for (name, pattern) in [
        ("3-flash-image-levels", "gemini-*flash-image*"),
        ("3-flash-lite-image-levels", "gemini-*flash-lite-image*"),
    ] {
        add(
            name,
            20,
            matcher(pattern, Some((3, 0)), Some((4, 0))),
            levels(&[Minimal, High]),
        );
    }
    for (name, pattern) in [
        ("gemma-no-thinking", "gemma*"),
        ("learnlm-no-thinking", "learnlm*"),
    ] {
        add(name, 40, matcher(pattern, None, None), unsupported.clone());
    }
    add(
        "robotics-er-1",
        50,
        matcher("*robotics-er-1*", None, None),
        budget(0, 24576, true),
    );
    add(
        "robotics-er-2",
        5,
        RuleMatcher {
            family: Some("robotics-er".into()),
            min_version: Some((2, 0)),
            max_version_exclusive: Some((3, 0)),
            ..Default::default()
        },
        levels(GEMINI_LEVELS),
    );
    add(
        "nano-banana-levels",
        30,
        matcher("*nano-banana*", None, None),
        levels(&[Minimal, Medium, High]),
    );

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

pub fn builtin_protocol_baseline(
    protocol: ProviderProtocol,
    dialect: Option<ChatDialect>,
) -> ResolvedModelCapabilities {
    let (mut caps, efforts) = protocol_baseline(protocol, dialect);
    caps.supported_efforts = efforts.to_vec();
    caps
}

pub(super) fn protocol_baseline(
    protocol: ProviderProtocol,
    dialect: Option<ChatDialect>,
) -> (ResolvedModelCapabilities, &'static [ReasoningEffort]) {
    let mut caps = ResolvedModelCapabilities {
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
        requires_call_signatures: false,
        supports_media_resolution: false,
        image_output: false,
        image_sizes: Vec::new(),
        extended_image_ratios: false,
        responses_image_tool_model_passthrough: false,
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
        ProviderProtocol::Messages => {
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
        ProviderProtocol::Gemini => {
            caps.reasoning_style = ReasoningStyle::Effort;
            caps.requires_call_signatures = true;
            caps.supports_media_resolution = true;
            return (caps, GEMINI_DEFAULT_LEVELS);
        }
        ProviderProtocol::Responses => {
            caps.reasoning_style = ReasoningStyle::Effort;
            return (caps, COMMON_REASONING_EFFORTS);
        }
        ProviderProtocol::ChatCompletion => {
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
