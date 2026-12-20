use super::*;
use crate::config::ProviderType;
use crate::error::AppResult;
use crate::handlers::DownstreamProtocol;
use crate::keyed_hash::Digest;
use crate::urp;
use std::collections::VecDeque;
use std::mem::size_of_val;
use std::sync::Mutex;

const MAX_CACHE_ENTRIES: usize = 512;
const MAX_CACHE_BYTES: usize = 128 * 1024 * 1024;
const MIN_PREFIX_NODES: usize = 8;
const TAIL_GUARD_NODES: usize = 4;

#[derive(Clone)]
pub(crate) struct CachedInputPrefix {
    pub(crate) prefixes: Arc<[Digest]>,
    pub(crate) input_bytes: usize,
}

#[derive(Clone, Copy)]
pub(crate) struct PrefixEncodeTarget<'a> {
    pub(crate) provider_type: ProviderType,
    pub(crate) channel_id: &'a str,
    pub(crate) dialect: ResponsesDialect,
    pub(crate) downstream: DownstreamProtocol,
    pub(crate) transport_identity: Option<Digest>,
}

#[derive(Clone, PartialEq, Eq)]
struct PrefixKey {
    identity: Digest,
    channel_id: String,
    downstream: DownstreamProtocol,
    dialect: ResponsesDialect,
}

struct PreparedEntry {
    nodes: Vec<urp::Node>,
    encoded_items: Vec<Value>,
    prefixes: Arc<[Digest]>,
    input_bytes: usize,
    charge_bytes: usize,
}

static CACHE: Mutex<VecDeque<(PrefixKey, Arc<PreparedEntry>)>> = Mutex::new(VecDeque::new());

fn lookup(key: &PrefixKey) -> Option<Arc<PreparedEntry>> {
    let cache = CACHE.lock().ok()?;
    cache
        .iter()
        .rev()
        .find(|(k, _)| k == key)
        .map(|(_, entry)| entry.clone())
}

fn remember(key: PrefixKey, entry: Arc<PreparedEntry>) {
    if entry.charge_bytes > MAX_CACHE_BYTES {
        return;
    }
    let mut retired = Vec::new();
    let Ok(mut cache) = CACHE.lock() else {
        return;
    };
    if let Some(pos) = cache.iter().position(|(k, _)| *k == key)
        && let Some(prev) = cache.remove(pos)
    {
        if prev.1.nodes.len() > entry.nodes.len()
            && entry.nodes[..] == prev.1.nodes[..entry.nodes.len()]
        {
            cache.push_back(prev);
            return;
        }
        retired.push(prev);
    }
    cache.push_back((key, entry));
    let mut total: usize = cache.iter().map(|(_, e)| e.charge_bytes).sum();
    while cache.len() > MAX_CACHE_ENTRIES || total > MAX_CACHE_BYTES {
        let Some(old) = cache.pop_front() else {
            break;
        };
        total = total.saturating_sub(old.1.charge_bytes);
        retired.push(old);
    }
    drop(cache);
    drop(retired);
}

fn has_disqualifying_node(node: &urp::Node) -> bool {
    matches!(
        node,
        urp::Node::Image { metadata, .. }
            if metadata.image_mask || metadata.image_markup || metadata.generated_image
    )
}

fn is_assistant_turn_end(node: &urp::Node) -> bool {
    matches!(
        node,
        urp::Node::Text {
            role: urp::OrdinaryRole::Assistant,
            cache_breakpoint: None,
            ..
        }
    )
}

fn is_user_turn_start(node: &urp::Node) -> bool {
    matches!(
        node,
        urp::Node::Text {
            role: urp::OrdinaryRole::User,
            ..
        } | urp::Node::Image {
            role: urp::OrdinaryRole::User,
            ..
        }
    )
}

fn tail_tool_results_closed(tail: &[urp::Node]) -> bool {
    for node in tail {
        let urp::Node::ToolResult { call_id, .. } = node else {
            continue;
        };
        let matched = tail.iter().any(|candidate| {
            matches!(
                candidate,
                urp::Node::ToolCall { call_id: cid, .. } if cid == call_id
            )
        });
        if !matched {
            return false;
        }
    }
    true
}

/// Picks a clean turn boundary `cut` in `inst_end..=max_cut` where an Assistant
/// plain-text reply just finished and a fresh User turn begins, with zero
/// tool-result or envelope coupling across `cut`.
fn find_safe_cut(nodes: &[urp::Node], inst_end: usize, limit: usize) -> Option<usize> {
    if limit <= inst_end + 2 {
        return None;
    }
    (inst_end + 2..=limit).rev().find(|&cut| {
        is_assistant_turn_end(&nodes[cut - 1])
            && is_user_turn_start(&nodes[cut])
            && tail_tool_results_closed(&nodes[cut..])
    })
}

fn encode_node_slice(
    template: &urp::UrpRequest,
    slice: &[urp::Node],
    mut encode: impl FnMut(&mut urp::UrpRequest, bool) -> AppResult<Value>,
) -> AppResult<Vec<Value>> {
    let mut seg = urp::UrpRequest::empty_with_model(template.model.clone(), template.stream);
    seg.input = slice.to_vec();
    let mut encoded = encode(&mut seg, true)?;
    let Some(Value::Array(items)) = encoded.as_object_mut().and_then(|o| o.remove("input")) else {
        return Ok(Vec::new());
    };
    Ok(items)
}

pub(crate) fn ws_turn_prefix_identity(
    transport_identity: Option<Digest>,
    ws_turn: Option<&ResponsesWsTurn>,
) -> Option<Digest> {
    transport_identity.or_else(|| {
        let turn = ws_turn.filter(|t| !t.detached)?;
        Some(history::digest(&(
            turn.connection_id,
            turn.body_session,
            &turn.downstream_stream_id,
        )))
    })
}

fn build_or_extend_entry(
    prior: Option<&Arc<PreparedEntry>>,
    req: &urp::UrpRequest,
    inst_end: usize,
    cut: usize,
    semantic: bool,
    encode: &mut impl FnMut(&mut urp::UrpRequest, bool) -> AppResult<Value>,
) -> AppResult<Arc<PreparedEntry>> {
    let target_nodes = &req.input[inst_end..cut];
    if let Some(prev) = prior {
        if prev.nodes.len() == target_nodes.len() && prev.nodes == target_nodes {
            return Ok(prev.clone());
        }
        if prev.nodes.len() < target_nodes.len()
            && target_nodes[..prev.nodes.len()] == prev.nodes[..]
        {
            let added_nodes = &target_nodes[prev.nodes.len()..];
            let added_items = encode_node_slice(req, added_nodes, encode)?;
            let mut prefixes = prev.prefixes.to_vec();
            let mut input_bytes = prev.input_bytes;
            History::extend_cached_input_hashes(
                &mut prefixes,
                &mut input_bytes,
                &added_items,
                semantic,
            );
            let mut nodes = Vec::with_capacity(target_nodes.len());
            nodes.extend_from_slice(&prev.nodes);
            nodes.extend_from_slice(added_nodes);
            let mut encoded_items =
                Vec::with_capacity(prev.encoded_items.len() + added_items.len());
            encoded_items.extend_from_slice(&prev.encoded_items);
            encoded_items.extend(added_items);
            let charge_bytes = input_bytes
                .saturating_mul(2)
                .saturating_add(size_of_val(nodes.as_slice()))
                .saturating_add(size_of_val(prefixes.as_slice()));
            return Ok(Arc::new(PreparedEntry {
                nodes,
                encoded_items,
                prefixes: Arc::from(prefixes),
                input_bytes,
                charge_bytes,
            }));
        }
    }
    let encoded_items = encode_node_slice(req, target_nodes, encode)?;
    let mut prefixes = Vec::with_capacity(encoded_items.len() + 1);
    prefixes.push(Digest::default());
    let mut input_bytes = 0usize;
    History::extend_cached_input_hashes(&mut prefixes, &mut input_bytes, &encoded_items, semantic);
    let nodes = target_nodes.to_vec();
    let charge_bytes = input_bytes
        .saturating_mul(2)
        .saturating_add(size_of_val(nodes.as_slice()))
        .saturating_add(size_of_val(prefixes.as_slice()));
    Ok(Arc::new(PreparedEntry {
        nodes,
        encoded_items,
        prefixes: Arc::from(prefixes),
        input_bytes,
        charge_bytes,
    }))
}

/// Encodes a post-transform `Responses` request while memoizing the stable
/// prefix of `req.input` (by exact `urp::Node` equality) alongside its precomputed
/// `History` prefix digests, eliminating $O(N)$ re-encoding and re-hashing on
/// multi-thousand-turn sessions.
pub(crate) fn encode_responses_with_prefix_cache(
    req: &mut urp::UrpRequest,
    target: PrefixEncodeTarget<'_>,
    consume_input: bool,
    mut encode: impl FnMut(&mut urp::UrpRequest, bool) -> AppResult<Value>,
) -> AppResult<(Value, Option<CachedInputPrefix>)> {
    let Some(identity) = target.transport_identity.filter(|_| {
        target.provider_type == ProviderType::Responses
            && !matches!(target.downstream, DownstreamProtocol::Gemini)
            && req.image_generation.is_none()
            && crate::payload::current().is_none_or(|p| p.is_empty())
    }) else {
        return encode(req, consume_input).map(|body| (body, None));
    };
    let inst_end = req
        .input
        .iter()
        .take_while(|n| n.is_responses_instruction())
        .count();
    if req.input.len() < inst_end + MIN_PREFIX_NODES
        || req.input[inst_end..]
            .iter()
            .any(|n| n.is_responses_instruction() || has_disqualifying_node(n))
    {
        return encode(req, consume_input).map(|body| (body, None));
    }
    let max_cut = req.input.len() - TAIL_GUARD_NODES;
    let Some(cut) = find_safe_cut(&req.input, inst_end, max_cut) else {
        return encode(req, consume_input).map(|body| (body, None));
    };
    let key = PrefixKey {
        identity,
        channel_id: target.channel_id.to_owned(),
        downstream: target.downstream,
        dialect: target.dialect,
    };
    let semantic = !matches!(target.downstream, DownstreamProtocol::Responses);
    let prior = lookup(&key);
    let entry = build_or_extend_entry(prior.as_ref(), req, inst_end, cut, semantic, &mut encode)?;
    remember(key, entry.clone());

    let mut body = if consume_input {
        req.input.drain(inst_end..cut);
        encode(req, true)?
    } else {
        let mut tail_req = req.clone_without_input();
        tail_req.input.reserve(inst_end + (req.input.len() - cut));
        tail_req.input.extend_from_slice(&req.input[..inst_end]);
        tail_req.input.extend_from_slice(&req.input[cut..]);
        encode(&mut tail_req, true)?
    };
    if let Some(tail_items) = body.get_mut("input").and_then(Value::as_array_mut) {
        let tail = std::mem::take(tail_items);
        tail_items.reserve(entry.encoded_items.len() + tail.len());
        tail_items.extend_from_slice(&entry.encoded_items);
        tail_items.extend(tail);
    }
    Ok((
        body,
        Some(CachedInputPrefix {
            prefixes: entry.prefixes.clone(),
            input_bytes: entry.input_bytes,
        }),
    ))
}
