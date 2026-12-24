//! Skips the encoding and hashing of input that the previous request of a session already had.
//!
//! The conversation is cut into parts, and each turn adds one. A part is found again by comparing
//! its nodes, so the body is always the one that [`responses::encode_request`] gives for the whole
//! request.

use super::*;
use crate::keyed_hash::Digest;
use crate::urp::{
    Kind, Layout, Losses, MediaUse, Message, Node, Protocol, Transcript, Unsupported,
    codec::{Upstream, responses},
};
use std::sync::Mutex;

const MAX_CACHE_ENTRIES: usize = 512;
const MAX_CACHE_BYTES: usize = 128 * 1024 * 1024;
const MIN_PREFIX_NODES: usize = 8;
/// Clients move their cache markers along the end of the conversation.
const TAIL_GUARD_NODES: usize = 4;

pub(crate) type CachedInputPrefix = Arc<history::InputPrefixes>;

/// Who sends the request where. It only selects the entry to compare with.
#[derive(Clone, Copy)]
pub(crate) struct PrefixEncodeTarget<'a> {
    pub(crate) auth: &'a crate::auth::AuthResult,
    pub(crate) channel_id: &'a str,
    pub(crate) options: ResponsesOptions,
    pub(crate) identity: Option<Digest>,
}

#[derive(PartialEq, Eq)]
struct PrefixKey {
    identity: Digest,
    channel_id: String,
    /// The encoder writes a request of another protocol by other rules, which depend on whether the
    /// model takes cache markers.
    native: bool,
    takes_markers: bool,
}

struct Part {
    nodes: Vec<Node>,
    /// The messages of the nodes. Their numbers count from the start of the conversation.
    messages: Vec<Message>,
    items: Vec<Value>,
    losses: Losses,
}

struct PreparedEntry {
    parts: Vec<Arc<Part>>,
    prefixes: CachedInputPrefix,
}

impl PreparedEntry {
    fn charge(&self) -> usize {
        let nodes: usize = self.parts.iter().map(|part| part.nodes.len()).sum();
        self.prefixes
            .input_bytes
            .saturating_mul(2)
            .saturating_add(nodes * size_of::<Node>())
            .saturating_add(history::InputPrefixes::budget(self.prefixes.len()))
    }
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
    if entry.charge() > MAX_CACHE_BYTES {
        return;
    }
    let mut retired = Vec::new();
    let Ok(mut cache) = CACHE.lock() else {
        return;
    };
    if let Some(pos) = cache.iter().position(|(k, _)| *k == key) {
        retired.extend(cache.remove(pos));
    }
    cache.push_back((key, entry));
    let mut total: usize = cache.iter().map(|(_, entry)| entry.charge()).sum();
    while cache.len() > MAX_CACHE_ENTRIES || total > MAX_CACHE_BYTES {
        let Some(old) = cache.pop_front() else {
            break;
        };
        total = total.saturating_sub(old.1.charge());
        retired.push(old);
    }
    drop(cache);
    drop(retired);
}

/// Whether the encoder writes the node without a look at the rest of the conversation.
fn stands_alone(request: &Request, node: &Node, native: bool) -> bool {
    let message = request.input.message(node);
    if message.is_some_and(|message| message.until_next_user) {
        return false;
    }
    match &node.kind {
        // The encoder makes up an id by position, and gives it to the call and its result.
        Kind::ToolCall(call) => call.call_id.is_some(),
        Kind::ToolResult(result) => result.call_id.is_some(),
        // These move into the controls of the request.
        Kind::ConfigUpdate(_) => native,
        Kind::Media(media) => !matches!(
            media.purpose,
            MediaUse::EditMask | MediaUse::EditMaskWhite | MediaUse::EditMarkup
        ),
        _ => true,
    }
}

/// Whether the encoder begins a new item with the node `at`, whatever stands around the two.
fn begins_item(nodes: &[Node], at: usize) -> bool {
    let (before, after) = (&nodes[..at], &nodes[at]);
    before.last().is_none_or(|last| last.role != after.role)
        && (after.msg.is_none() || before.iter().rev().find_map(|node| node.msg) != after.msg)
}

/// The `input` that the encoder writes for a request which has nothing else.
pub(super) fn encode_items(
    request: Request,
    upstream: &Upstream<'_>,
    losses: &mut Losses,
) -> Result<Vec<Value>, Unsupported> {
    let mut body = responses::encode_request(request, upstream, losses)?;
    Ok(match body["input"].take() {
        Value::Array(items) => items,
        _ => Vec::new(),
    })
}

pub(crate) fn ws_turn_prefix_identity(
    transport_identity: Option<Digest>,
    ws_turn: Option<&ResponsesWsTurn>,
) -> Option<Digest> {
    let Some(turn) = ws_turn.filter(|t| !t.detached) else {
        return transport_identity;
    };
    Some(history::digest(&(
        turn.connection_id,
        turn.body_session,
        &turn.downstream_stream_id,
    )))
}

/// Finds the parts that `input` begins with, and encodes the rest of it as another one.
fn build_entry(
    prior: Option<Arc<PreparedEntry>>,
    mut input: Transcript,
    native: Option<Native>,
    upstream: &Upstream<'_>,
) -> Result<Arc<PreparedEntry>, Unsupported> {
    let (mut nodes, mut messages) = (0, 0);
    let known = prior.as_ref().map_or(&[][..], |prior| &prior.parts);
    let same = |part: &&Arc<Part>| {
        let ends = (nodes + part.nodes.len(), messages + part.messages.len());
        let same = input.nodes.get(nodes..ends.0) == Some(&part.nodes)
            && input.messages.get(messages..ends.1) == Some(&part.messages)
            && (ends.0 == input.nodes.len() || begins_item(&input.nodes, ends.0));
        if same {
            (nodes, messages) = ends;
        }
        same
    };
    let mut parts: Vec<_> = known.iter().take_while(same).cloned().collect();
    let complete = prior.filter(|prior| prior.parts.len() == parts.len());
    if nodes == input.nodes.len()
        && let Some(prior) = complete
    {
        return Ok(prior);
    }
    let mut prefixes = match complete {
        Some(prior) => (*prior.prefixes).clone(),
        None => {
            let mut prefixes = history::InputPrefixes::suffix(None, 0);
            for part in &parts {
                History::extend_cached_input_hashes(&mut prefixes, &part.items);
            }
            prefixes
        }
    };
    if nodes < input.nodes.len() {
        let mut part = Part {
            nodes: input.nodes[nodes..].to_vec(),
            messages: input.messages[messages..].to_vec(),
            items: Vec::new(),
            losses: Losses::default(),
        };
        let request = Request {
            input: input.split_off(nodes),
            native,
            ..Request::default()
        };
        part.items = encode_items(request, upstream, &mut part.losses)?;
        History::extend_cached_input_hashes(&mut prefixes, &part.items);
        parts.push(Arc::new(part));
    }
    Ok(Arc::new(PreparedEntry {
        parts,
        prefixes: Arc::new(prefixes),
    }))
}

/// Does the same as [`responses::encode_request`], and also returns the digests of the input that
/// it did not have to read again, for the [`History`] of the request.
pub(crate) fn encode_responses_with_prefix_cache(
    mut request: Request,
    upstream: &Upstream<'_>,
    losses: &mut Losses,
    target: PrefixEncodeTarget<'_>,
) -> Result<(Value, Option<CachedInputPrefix>), Unsupported> {
    let native = request
        .native
        .as_ref()
        .is_some_and(|native| native.origin() == Protocol::Responses);
    let nodes = &request.input.nodes;
    // Instructions of this protocol stand outside of the input.
    let start = if native {
        request.input.instructions()
    } else {
        0
    };
    let continues = target.options.pooled() || target.options.store_continuation;
    let cut = if continues
        && nodes.len() >= start + MIN_PREFIX_NODES
        && crate::payload::current().is_none_or(|payload| payload.is_empty())
        && nodes
            .iter()
            .all(|node| stands_alone(&request, node, native))
    {
        let last = nodes.len() - TAIL_GUARD_NODES;
        (start + 1..=last).rev().find(|&at| begins_item(nodes, at))
    } else {
        None
    };
    let Some(cut) = cut else {
        return responses::encode_request(request, upstream, losses).map(|body| (body, None));
    };
    let key = PrefixKey {
        identity: policy_digest(&(
            principal(target.auth),
            &target.auth.transforms,
            target.identity,
        )),
        channel_id: target.channel_id.to_owned(),
        native,
        takes_markers: upstream.capabilities.supports_explicit_cache_breakpoints,
    };
    let rest = request.input.split_off(cut);
    let prefix = request.input.split_off(start);
    request.input.append(rest);
    let layout = native.then(|| Native::new(Protocol::Responses, Layout::default()));
    let entry = build_entry(lookup(&key), prefix, layout, upstream)?;
    remember(key, entry.clone());

    let mut body = responses::encode_request(request, upstream, losses)?;
    let mut rest = match body["input"].take() {
        Value::Array(rest) => rest,
        _ => Vec::new(),
    };
    let known = entry.parts.iter().map(|part| part.items.len());
    let mut items = Vec::with_capacity(known.sum::<usize>() + rest.len());
    for part in &entry.parts {
        items.extend_from_slice(&part.items);
        losses.merge(&part.losses);
    }
    items.append(&mut rest);
    body["input"] = Value::Array(items);
    Ok((body, Some(entry.prefixes.clone())))
}
