//! What a request needs after the rules ran and before the encoder writes it.

use super::builtins::{self, ProtocolToolRules};
use super::conversation;
use super::images;
use super::tools::{Aliases, Settings, lower_with};
use crate::error::AppError;
use crate::glob::case_sensitive_glob_match;
use crate::urp::{
    Effort, Kind, Losses, Modality, Node, Owner, Protocol, ReasoningMode, Request, Sealed, Target,
    capabilities::{
        CapabilityCatalog, DisabledThinkingWire, EffortModelSuffixRule, ReasoningStyle,
        ResolvedModelCapabilities,
    },
};
use axum::http::StatusCode;
use serde_json::Number;

pub use conversation::unanswered_calls;

/// Where the request goes, and on whose behalf.
#[derive(Clone, Copy)]
pub struct Route<'a> {
    pub target: Target,
    pub capabilities: &'a ResolvedModelCapabilities,
    /// For the abilities of `logical_model`, which another model may stand in for.
    pub catalog: &'a CapabilityCatalog,
    pub tool_rules: &'a ProtocolToolRules,
    /// The model that the client asked for.
    pub logical_model: &'a str,
    /// Whether the client speaks another protocol than the target.
    pub foreign_client: bool,
    /// The upstream model, which cannot read the state of another one. Absent when the names in the
    /// history came from another Monoize and the key does not ask for them.
    pub sealed_by: Option<&'a str>,
    /// The key wants every sealed state to name its issuer.
    pub names_issuers: bool,
}

/// The request cannot go to this target, or to any.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct Refused {
    pub code: &'static str,
    pub message: String,
    /// Another channel may be able to serve the request.
    pub is_capability: bool,
}

impl Refused {
    pub(super) fn invalid(message: impl Into<String>) -> Self {
        Self {
            code: "invalid_request",
            message: message.into(),
            is_capability: false,
        }
    }

    pub(super) fn incapable(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            is_capability: true,
        }
    }
}

impl From<Refused> for AppError {
    fn from(refused: Refused) -> Self {
        let mut error = Self::new(StatusCode::BAD_REQUEST, refused.code, refused.message);
        error.target_capability = refused.is_capability;
        error
    }
}

pub fn prepare(
    request: &mut Request,
    route: &Route<'_>,
    losses: &mut Losses,
) -> Result<Aliases, Refused> {
    let caps = route.capabilities;
    let protocol = route.target.protocol;
    let settings = Settings::of(caps).map_err(Refused::invalid)?;
    if route.foreign_client && !route.names_issuers {
        hand_on_state(request, protocol);
    }
    // An envelope names the protocol of its state, whatever the key wants now.
    crate::urp::codec::seal::open_history(&mut request.input.nodes, losses);
    super::compaction::prepare(request, protocol)?;
    check_answer(request, route)?;
    if let Some(model) = route.sealed_by {
        drop_state_of_others(request, protocol, model, losses);
    }
    let discovery = super::tools::discovery::prepare(request, route);
    conversation::drop_unanswered(&mut request.input.nodes);
    images::prepare(request, route)?;
    if route.foreign_client {
        limit_sampling(request, caps, losses);
    }
    builtins::filter(request, route.target, route.tool_rules, losses)?;
    if let Some(wire) = caps.system_role_wire {
        conversation::name_system_role(&mut request.input.nodes, wire);
    }
    if caps.merge_consecutive_roles {
        conversation::merge_roles(&mut request.input);
    }
    if let Some(text) = &caps.append_empty_user {
        conversation::end_with_user(&mut request.input.nodes, text);
    }
    if protocol == Protocol::ChatCompletion {
        if caps.extract_markdown_images {
            conversation::show_images_as_markdown(&mut request.input.nodes);
        }
        if let Some(tag) = caps.chat_think_xml_tag.as_deref()
            && caps.chat_think_xml_encode
        {
            conversation::enclose_thoughts(&mut request.input, tag);
        }
    }
    if let Some(rules) = &caps.effort_model_suffixes {
        name_effort(request, rules);
    }
    if protocol == Protocol::Responses && request.compaction == Some(crate::urp::Compact::Window) {
        request.history.store = None;
        request.stream = None;
    } else if let Some(stream) = caps.force_upstream_stream {
        request.stream = Some(stream);
    }
    let settings = Settings {
        client_search: discovery.as_deref(),
        ..settings
    };
    let mut aliases = lower_with(request, protocol, settings, losses);
    if let Some(name) = discovery {
        aliases.client_search(name);
    }
    Ok(aliases)
}

/// Refuses a request whose answer would lack what the client asked for, without a word about it.
fn check_answer(request: &Request, route: &Route<'_>) -> Result<(), Refused> {
    let streams = request.stream == Some(true);
    let forced = route.capabilities.force_upstream_stream;
    // Only a layout holds the answers after the first one, and it does not outlast a change of the
    // protocol, or of a stream into a body.
    let loses_layout = route.foreign_client || forced.is_some_and(|forced| forced != streams);
    if loses_layout && request.candidates.is_some_and(|count| count > 1) {
        return Err(Refused::incapable(
            "unsupported_candidates",
            "multiple choices or candidates need an upstream that speaks the protocol of the client",
        ));
    }
    if !route.foreign_client {
        return Ok(());
    }
    let target = route.target.protocol;
    let draws = request.output_modalities.is_empty() && request.image_generation.is_some();
    let mut wanted = request
        .output_modalities
        .iter()
        .chain(draws.then_some(&Modality::Image));
    // An image without words still answers a client that takes both.
    let missing =
        wanted.find(|kind| **kind != Modality::Text && !target.output_modalities().contains(kind));
    if let Some(kind) = missing {
        return Err(Refused::incapable(
            "unsupported_output_modality",
            format!(
                "{} upstreams have no {} output",
                target.as_str(),
                kind.as_str()
            ),
        ));
    }
    images::check_options(request, target)
}

/// Without envelopes nobody can tell who sealed a thought. The key accepts that, so the provider
/// gets it and decides. Gemini refuses the whole request over a signature that it did not make.
fn hand_on_state(request: &mut Request, protocol: Protocol) {
    if protocol == Protocol::Gemini {
        return;
    }
    let is_unnamed = |sealed: &Sealed| sealed.model.is_none() && sealed.origin != protocol;
    let has_unnamed = |node: &Node| {
        matches!(&node.kind, Kind::Reasoning(thought)
            if thought.sealed.as_ref().is_some_and(is_unnamed))
    };
    let nodes = request.input.nodes.iter_mut();
    for node in nodes.filter(|node| has_unnamed(node)) {
        if let Kind::Reasoning(thought) = &mut node.kind
            && let Some(sealed) = &mut thought.sealed
        {
            sealed.origin = protocol;
        }
    }
}

/// Removes what another model of the same protocol sealed, because only its issuer can read it. The
/// encoder leaves out the state of another protocol.
fn drop_state_of_others(
    request: &mut Request,
    protocol: Protocol,
    model: &str,
    losses: &mut Losses,
) {
    drop_reasoning(request, losses, |state| {
        state.is_some_and(|s| {
            s.origin == protocol && s.model.as_deref().is_some_and(|issuer| issuer != model)
        })
    });
}

/// Omit complete thoughts (including their IDs), but only the signature on a tool or text part.
pub(crate) fn drop_reasoning(
    request: &mut Request,
    losses: &mut Losses,
    reject: impl Fn(Option<&Sealed>) -> bool,
) {
    let drop_signature = |sealed: &Sealed| reject(Some(sealed));
    let mut follows_dropped = false;
    request.input.nodes.retain_mut(|node| {
        if let Kind::Reasoning(thought) = &node.kind {
            let is_dropped =
                reject(thought.sealed.as_ref()) || (follows_dropped && thought.continues);
            follows_dropped = is_dropped;
            if is_dropped {
                losses.add(Owner::Node, None, "reasoning");
            }
            return !is_dropped;
        }
        follows_dropped = false;
        let parts = match &node.kind {
            // A signed Messages checkpoint is indivisible, including across model changes.
            Kind::Compaction(_) => return true,
            Kind::ToolResult(result) => result.output.as_slice(),
            _ => &[],
        };
        let mut signed = std::iter::once(&**node).chain(parts);
        if !signed.any(|node| node.signature.as_ref().is_some_and(drop_signature)) {
            return true;
        }
        let Node {
            signature, kind, ..
        } = &mut **node;
        let mut signatures = vec![signature];
        if let Kind::ToolResult(result) = kind {
            signatures.extend(result.output.iter_mut().map(|part| &mut part.signature));
        }
        for signature in signatures {
            if signature.take_if(|sealed| drop_signature(sealed)).is_some() {
                losses.add(Owner::Node, None, "signature");
            }
        }
        true
    });
}

/// Whether the model will think, as far as the request tells.
fn thinks(request: &Request, caps: &ResolvedModelCapabilities) -> bool {
    let style = caps.reasoning_style;
    if style == ReasoningStyle::Unsupported {
        return false;
    }
    if caps.disabled_thinking_wire == DisabledThinkingWire::Omit
        || (style == ReasoningStyle::Budget && !caps.budget_can_disable)
    {
        return true;
    }
    let Some(reasoning) = &request.reasoning else {
        return false;
    };
    if reasoning.is_disabled() {
        return false;
    }
    let shows = reasoning
        .summary
        .as_deref()
        .is_some_and(|summary| summary != "none");
    matches!(
        reasoning.mode,
        Some(ReasoningMode::Enabled | ReasoningMode::Adaptive | ReasoningMode::BetweenTools)
    ) || reasoning.effort.is_some()
        || reasoning.persistent.is_some()
        || reasoning.budget_tokens.is_some_and(|budget| budget > 0)
        || (style == ReasoningStyle::AdaptiveEffort && shows)
}

/// Removes sampling controls that the model rejects. A client of the same protocol gets the error
/// of the provider instead.
fn limit_sampling(request: &mut Request, caps: &ResolvedModelCapabilities, losses: &mut Losses) {
    let limits = &caps.sampling;
    let thinks = thinks(request, caps);
    let outside = |value: &Option<Number>, min: Option<f64>, max: Option<f64>| {
        let value = value.as_ref().and_then(Number::as_f64);
        value.is_some_and(|value| {
            min.is_some_and(|min| value < min) || max.is_some_and(|max| value > max)
        })
    };
    let temperature = limits.thinking_temperature;
    let rejected = [
        limits.allow_temperature == Some(false)
            || (thinks && outside(&request.temperature, temperature, temperature)),
        limits.allow_top_p == Some(false)
            || (thinks
                && outside(
                    &request.top_p,
                    limits.thinking_top_p_min,
                    limits.thinking_top_p_max,
                )),
        limits.allow_top_k == Some(false) || (thinks && limits.thinking_allow_top_k == Some(false)),
    ];
    let controls = [
        ("temperature", &mut request.temperature),
        ("top_p", &mut request.top_p),
        ("top_k", &mut request.top_k),
    ];
    for ((name, control), rejected) in controls.into_iter().zip(rejected) {
        if rejected && control.take().is_some() {
            losses.add(Owner::Request, None, name);
        }
    }
}

/// Puts the effort into the model name, for an upstream that has a model for each effort.
fn name_effort(request: &mut Request, rules: &[EffortModelSuffixRule]) {
    let effort = request.reasoning.as_ref().and_then(|it| it.effort.as_ref());
    let Some(effort) = effort.filter(|effort| !matches!(effort, Effort::Other(_))) else {
        return;
    };
    let rule = rules
        .iter()
        .find(|rule| case_sensitive_glob_match(&rule.pattern, &request.model));
    if let Some(rule) = rule {
        let suffix = rule.suffix.replace("{effort}", effort.as_str());
        request.model.push_str(&suffix);
    }
}
