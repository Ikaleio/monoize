//! Rewrites a request for a protocol that lacks something the conversation uses.

use crate::urp::{
    CacheBreakpoint, CachePlacement, ConfigUpdate, Kind, Losses, Node, Owner, Protocol,
    ReasoningConfig, Request, Role, Shared, Tool, ToolChange, ToolEntry, ToolRef, ToolSpec,
    ToolSyntax, Transcript,
};
use std::borrow::BorrowMut;
use std::collections::{HashMap, HashSet};
use xxhash_rust::xxh3::xxh3_128;

/// Whether a codec of `protocol` wrote the message of the node.
pub(super) fn is_native(transcript: &Transcript, node: &Node, protocol: Protocol) -> bool {
    transcript
        .message(node)
        .and_then(|message| message.native.as_ref())
        .is_some_and(|native| native.origin() == protocol)
}

/// Applies config updates of other protocols to the request itself, and removes their nodes. The
/// model then has the final tools from the start of the conversation.
pub(super) fn fold_config_updates(
    request: &mut Request,
    target: Protocol,
    upstream: &super::Upstream<'_>,
    losses: &mut Losses,
) {
    let messages = request
        .native
        .as_ref()
        .is_some_and(|n| n.origin() == Protocol::Messages);
    let incremental =
        messages && target == Protocol::Responses && upstream.capabilities.supports_tool_search;
    fold_updates(request, target, incremental);
    if messages {
        super::deferred::load(request, incremental, losses);
    }
    // Clearing old result bodies must not revoke the tools they made available.
    super::context::apply(request);
}

fn fold_updates(request: &mut Request, target: Protocol, incremental: bool) {
    let nodes = &request.input.nodes;
    let foreign = |node: &Node| {
        matches!(node.kind, Kind::ConfigUpdate(_))
            && !is_native(&request.input, node, target)
            && node.layout(target).is_none()
    };
    if !request.input.iter().any(foreign) {
        return;
    }
    // A later removal must win; additional_tools can add but cannot revoke a definition.
    let append = incremental
        && request.input.iter().all(|node| {
            !matches!(&node.kind, Kind::ConfigUpdate(update)
            if matches!(&update.tools, Some(ToolChange::Edit { remove, .. }) if !remove.is_empty()))
        });
    let marks: Vec<bool> = request.input.iter().map(foreign).collect();
    let last_answer = nodes.iter().rposition(|node| node.role == Role::Assistant);
    let nodes = std::mem::take(&mut request.input.nodes);
    for (index, (node, mark)) in nodes.into_iter().zip(marks).enumerate() {
        if !mark || (append && super::deferred::is_addition(&node)) {
            request.input.nodes.push(node);
            continue;
        }
        let answered = last_answer.is_some_and(|last| last > index);
        if let Kind::ConfigUpdate(update) = node.into_inner().kind
            && !(update.turn_only && answered)
        {
            apply_update(request, *update);
        }
    }
}

fn apply_update(request: &mut Request, update: ConfigUpdate) {
    let ConfigUpdate {
        tools,
        reasoning,
        response_format,
        turn_only: _,
    } = update;
    match tools {
        Some(ToolChange::Replace { tools }) => {
            let known = std::mem::take(&mut request.tools);
            for entry in tools {
                match entry {
                    ToolEntry::Define(tool) => request.tools.push(*tool),
                    ToolEntry::Enable(tool) => request.tools.extend(
                        known
                            .iter()
                            .filter(|known| refers_to(&tool, known))
                            .cloned(),
                    ),
                }
            }
        }
        Some(ToolChange::Edit { add, remove }) => {
            request
                .tools
                .retain(|tool| !remove.iter().any(|gone| refers_to(gone, tool)));
            for entry in add {
                match entry {
                    ToolEntry::Define(tool) => {
                        request.tools.retain(|known| known.name != tool.name);
                        request.tools.push(*tool);
                    }
                    ToolEntry::Enable(reference) => request
                        .tools
                        .iter_mut()
                        .filter(|tool| refers_to(&reference, tool))
                        .for_each(|tool| tool.deferred = None),
                }
            }
        }
        None => {}
    }
    if let Some(update) = reasoning {
        merge_reasoning(request.reasoning.get_or_insert_default(), update);
    }
    if response_format.is_some() {
        request.response_format = response_format;
    }
}

fn merge_reasoning(config: &mut ReasoningConfig, update: ReasoningConfig) {
    let ReasoningConfig {
        effort,
        mode,
        budget_tokens,
        summary,
        display,
        returned,
        encrypted,
        context,
        persistent,
    } = update;
    config.effort = effort.or(config.effort.take());
    config.mode = mode.or(config.mode.take());
    config.budget_tokens = budget_tokens.or(config.budget_tokens);
    config.summary = summary.or(config.summary.take());
    config.display = display.or(config.display.take());
    config.returned = returned.or(config.returned);
    config.encrypted = encrypted.or(config.encrypted);
    config.context = context.or(config.context.take());
    config.persistent = persistent.or(config.persistent.take());
}

/// Whether a reference means this tool.
pub(super) fn refers_to(reference: &ToolRef, tool: &Tool) -> bool {
    let named = |name: &str| tool.name.as_deref() == Some(name);
    match (reference, &tool.spec) {
        (ToolRef::Client { name, syntax, .. }, ToolSpec::Function { .. }) => {
            named(name) && *syntax == ToolSyntax::Function
        }
        (ToolRef::Client { name, syntax, .. }, ToolSpec::Custom { .. }) => {
            named(name) && *syntax == ToolSyntax::Custom
        }
        (ToolRef::Namespace { name }, ToolSpec::Namespace { .. }) => named(name),
        (
            ToolRef::Builtin { tool, server, .. },
            ToolSpec::Builtin {
                tool: kind,
                server: at,
                ..
            },
        ) => tool == kind && (server.is_none() || server == at),
        _ => false,
    }
}

/// Moves the marker of a message object to its last node, for a protocol that marks parts only.
pub(super) fn settle_message_markers(transcript: &mut Transcript, target: Protocol) {
    for index in (0..transcript.nodes.len()).rev() {
        let node = &transcript.nodes[index];
        if is_native(transcript, node, target) {
            continue;
        }
        let Some(id) = node.msg else { continue };
        let message = transcript.messages.get_mut(id.0 as usize);
        let marked = message.filter(|message| message.cache.is_some());
        if let Some(cache) = marked.and_then(|message| message.cache.take()) {
            transcript.nodes[index].cache.get_or_insert(cache);
        }
    }
}

/// Called once, on the block or chunk that introduces the call. The client echoes this id on
/// both the call and its result, including parallel calls to the same function.
pub(super) fn client_call_id(id: Option<String>, native: bool) -> Option<String> {
    id.or_else(|| (!native).then(|| format!("call_{}", uuid::Uuid::new_v4().simple())))
}

/// Gives each call an id that `valid` accepts, and its results the same one. The ids depend only on
/// the conversation up to the call, so that a longer history repeats them.
pub(super) fn assign_call_ids(nodes: &mut [Shared<Node>], valid: impl Fn(&str) -> bool) {
    let mut open: HashMap<String, Vec<String>> = HashMap::new();
    let mut taken: HashSet<String> = HashSet::new();
    let alias = |id: &str| format!("call_mz{:030x}", xxh3_128(id.as_bytes()) >> 8);
    for (index, node) in nodes.iter_mut().enumerate() {
        match &mut node.kind {
            Kind::ToolCall(call) => {
                let id = match call.call_id.take() {
                    Some(id) if valid(&id) => id,
                    Some(id) => alias(&id),
                    None => {
                        let id = alias(&format!("{index}:{}", call.name));
                        open.entry(call.name.clone()).or_default().push(id.clone());
                        id
                    }
                };
                taken.insert(id.clone());
                call.call_id = Some(id);
            }
            Kind::ToolResult(result) => {
                result.call_id = match result.call_id.take() {
                    Some(id) if valid(&id) => Some(id),
                    Some(id) => Some(alias(&id)),
                    // The result belongs to the earliest open call of the same name.
                    None => result
                        .name
                        .as_ref()
                        .and_then(|name| open.get_mut(name))
                        .filter(|ids| !ids.is_empty())
                        .map(|ids| ids.remove(0)),
                };
            }
            _ => {}
        }
    }
}

/// Joins each reasoning node with the surfaces of the same thought that follow it.
pub(super) fn join_reasoning<N: BorrowMut<Node> + Into<Node>>(nodes: Vec<N>) -> Vec<N> {
    let mut joined: Vec<N> = Vec::with_capacity(nodes.len());
    let is_thought = |node: &Node| matches!(node.kind, Kind::Reasoning(_));
    let continues =
        |node: &Node| matches!(&node.kind, Kind::Reasoning(thought) if thought.continues);
    for node in nodes {
        let open = joined.last_mut();
        let open = open.filter(|last| continues(node.borrow()) && is_thought((**last).borrow()));
        let Some(open) = open else {
            joined.push(node);
            continue;
        };
        if let (Kind::Reasoning(thought), Kind::Reasoning(more)) =
            (&mut open.borrow_mut().kind, node.into().kind)
        {
            thought.text.extend(more.text);
            thought.summary.extend(more.summary);
            thought.logprobs.extend(more.logprobs);
            thought.sealed = thought.sealed.take().or(more.sealed);
            thought.redacted &= more.redacted;
        }
    }
    joined
}

/// Fits the markers of another protocol to one that accepts only the lifetimes `ttls`. `None`
/// means that the model takes no markers.
pub(super) fn translate_markers(request: &mut Request, ttls: Option<&[&str]>, losses: &mut Losses) {
    request.each_marker(&mut |marker| {
        let Some(ttls) = ttls else {
            if marker.take().is_some() {
                losses.add(Owner::Node, None, "cache");
            }
            return;
        };
        if let Some(CacheBreakpoint { ttl, .. }) = marker
            && ttl.take_if(|ttl| !ttls.contains(&ttl.as_str())).is_some()
        {
            losses.add(Owner::Node, None, "cache.ttl");
        }
    });
}

/// Drops markers of the gateway, the earliest first, until the request holds at most `limit`. Those
/// of the client stay, so that the provider can report its mistake.
pub(super) fn limit_markers(request: &mut Request, limit: usize) {
    let mut count = usize::from(request.cache.placement == Some(CachePlacement::Implicit));
    request.each_marker(&mut |marker| count += usize::from(marker.is_some()));
    request.each_marker(&mut |marker| {
        if count > limit && marker.take_if(|marker| marker.managed).is_some() {
            count -= 1;
        }
    });
}
