//! Which members of a native request reach an upstream of the same protocol.
//!
//! Another protocol never sees them. Within one protocol, a member that URP does not represent is
//! forwarded, so that a new one works before the gateway knows it. Two kinds are left out and listed
//! in [`Losses`]: a member that another vendor defined, and one that lets another model answer.

use super::{Kind, Losses, Node, Owner, Protocol, Request};
use crate::urp::ChatDialect::{self, DeepSeek, Generic, OpenRouter, Vercel};
use serde_json::Value;

/// Where a request goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pub protocol: Protocol,
    /// The vendor behind a Chat endpoint. No other protocol reads it.
    pub dialect: ChatDialect,
}

#[derive(Debug, Clone, Copy)]
pub struct ForwardPolicy<'a> {
    pub target: Target,
    /// Top-level members that the operator forwards although this policy would not.
    pub allowed: &'a [String],
    /// Members by path, such as `provider.order`, that the upstream rejects. They win over `allowed`.
    pub blocked: &'a [String],
    /// Whether the provider may answer with another model.
    pub fallback: bool,
}

/// Members that let another model answer. A request is priced and authorized by its own model, so
/// they need [`ForwardPolicy::fallback`].
const SWITCHES_MODEL: &[&str] = &[
    "models",
    "fallbacks",
    "providerOptions.gateway.models",
    "generationConfig.routingConfig",
    "generationConfig.modelSelectionConfig",
];

/// Chat members that one vendor added, with the dialects that accept them. A vendor without a
/// dialect of its own is only reached through [`Generic`], which accepts every member but those of
/// the Vercel gateway.
const VENDOR_MEMBERS: &[(&[ChatDialect], &[&str])] = &[
    (
        &[Generic, DeepSeek],
        &["safety_check", "thinking", "title", "user_id"],
    ),
    (
        &[Generic, OpenRouter],
        &[
            "cache_control",
            "debug",
            "deferred_tools",
            "image_config",
            "include_reasoning",
            "min_p",
            "plugins",
            "repetition_penalty",
            "route",
            "stop_server_tools_when",
            "structured_outputs",
            "top_a",
            "top_k",
            "trace",
        ],
    ),
    (
        &[Generic, OpenRouter, Vercel],
        &["provider", "reasoning", "session_id"],
    ),
    (&[Vercel], &["providerOptions"]),
    (
        &[Generic],
        &[
            "chat_template_kwargs",
            "clear_thinking",
            "enable_code_interpreter",
            "enable_search",
            "enable_thinking",
            "guardrails",
            "guidelines",
            "preserve_thinking",
            "random_seed",
            "reasoning_format",
            "request_id",
            "safe_prompt",
            "search_options",
            "search_parameters",
            "stop_token_ids",
            "thinking_budget",
            "tool_stream",
        ],
    ),
];

/// Members that this gateway adds to a Responses reasoning item, because OpenWebUI fails without
/// them. A client sends them back with the history, and OpenAI rejects them there.
const ADDED_TO_REASONING: &[&str] = &["started_at", "duration", "source", "text"];

impl ForwardPolicy<'_> {
    /// Removes what the target must not receive.
    pub fn apply(&self, request: &mut Request, losses: &mut Losses) {
        let has_added = |node: &Node| {
            let layout = node.layout(Protocol::Responses);
            let is_added = |member: &&str| layout.is_some_and(|own| own.get(member).is_some());
            matches!(node.kind, Kind::Reasoning(_)) && ADDED_TO_REASONING.iter().any(is_added)
        };
        let nodes = request.input.nodes.iter_mut();
        for node in nodes.filter(|node| has_added(node)) {
            remove_added(node);
        }
        if !self.fallback && request.fallback.take().is_some() {
            losses.add(Owner::Request, None, "fallback");
        }
        let protocol = self.target.protocol;
        let Some(native) = request
            .native
            .as_mut()
            .filter(|native| native.origin() == protocol)
        else {
            return;
        };
        let switches: &[&str] = if self.fallback { &[] } else { SWITCHES_MODEL };
        for path in switches
            .iter()
            .copied()
            .chain(self.blocked.iter().map(String::as_str))
        {
            if native.remove_unknown(path) {
                losses.add(Owner::Request, Some(protocol), path);
            }
        }
        native.retain_unknown(|path, value| {
            let keep = value.is_null() || self.allows(path) || self.target.accepts(root(path));
            if !keep {
                losses.add(Owner::Request, Some(protocol), path);
            }
            keep
        });
    }

    fn allows(&self, path: &str) -> bool {
        self.allowed.iter().any(|name| name == root(path))
    }
}

impl Target {
    fn accepts(&self, member: &str) -> bool {
        self.protocol != Protocol::ChatCompletion
            || VENDOR_MEMBERS
                .iter()
                .find(|(_, members)| members.contains(&member))
                .is_none_or(|(dialects, _)| dialects.contains(&self.dialect))
    }
}

fn remove_added(node: &mut Node) {
    if let Some(native) = &mut node.native {
        for member in ADDED_TO_REASONING {
            native.remove_unknown(member);
        }
    }
}

fn root(path: &str) -> &str {
    path.split_once('.').map_or(path, |(root, _)| root)
}

/// Removes the value at `path` inside `value`.
pub(super) fn remove_value(value: &mut Value, path: &str) -> bool {
    match path.split_once('.') {
        Some((key, rest)) => value
            .get_mut(key)
            .is_some_and(|inner| remove_value(inner, rest)),
        None => value
            .as_object_mut()
            .is_some_and(|object| object.shift_remove(path).is_some()),
    }
}
