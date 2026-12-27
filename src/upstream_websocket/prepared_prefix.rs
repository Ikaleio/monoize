//! Skips the encoding and hashing of input that the previous request of a session already had.
//!
//! Each turn adds a cut, with a digest of everything before it. The next request hashes its own nodes
//! once, and continues from the last cut that agrees. The body never comes from here, so it is always
//! the one that [`responses::encode_request`] gives for the whole request.

use super::*;
use crate::keyed_hash::{self, Digest};
use crate::urp::{
    Kind, Layout, Losses, MediaUse, Node, Protocol, Role, Shared, Transcript, Unsupported,
    codec::{Upstream, responses},
};
use crate::urp_spine::cache;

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

/// The end of a turn in the conversation.
#[derive(Clone, Copy)]
struct Cut {
    nodes: usize,
    /// Of all nodes before the cut, and the messages that hold them.
    digest: Digest,
    input: history::InputEnd,
}

struct HashedInput {
    cuts: Vec<Cut>,
    prefixes: CachedInputPrefix,
}

impl HashedInput {
    fn charge(&self) -> usize {
        self.cuts.capacity() * size_of::<Cut>()
            + history::InputPrefixes::budget(self.prefixes.len())
    }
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
fn begins_item(nodes: &[Shared<Node>], at: usize) -> bool {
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

/// The digest of everything up to the first words of the user. Agents that work side by side share a
/// session, but each one has a task of its own.
fn opening(input: &Transcript) -> Digest {
    let nodes = &input.nodes;
    let end = nodes.iter().position(|node| node.role == Role::User);
    let mut hasher = keyed_hash::hasher();
    for node in &nodes[..end.map_or(0, |at| at + 1)] {
        hasher.update(node.digest());
    }
    keyed_hash::digest(&hasher)
}

/// How many of the known cuts the conversation still has, and the digest of all its nodes.
fn compare(known: &[Cut], input: &Transcript) -> (usize, Digest) {
    let nodes = &input.nodes;
    let mut hasher = keyed_hash::hasher();
    let (mut same, mut at, mut message) = (0, 0, None);
    let mut hash_to = |end: usize| {
        for node in &nodes[at..end] {
            if message != node.msg {
                message = node.msg;
                let holder = message.and_then(|id| input.messages.get(id.0 as usize));
                hasher.update(holder.map_or(&[0; 16], |holder| holder.digest()));
            }
            hasher.update(node.digest());
        }
        at = end;
        keyed_hash::digest(&hasher)
    };
    for cut in known {
        if cut.nodes > nodes.len()
            || (cut.nodes < nodes.len() && !begins_item(nodes, cut.nodes))
            || hash_to(cut.nodes) != cut.digest
        {
            break;
        }
        same += 1;
    }
    (same, hash_to(nodes.len()))
}

/// Hashes the items of a conversation from the first turn on that `known` does not have.
fn extend(
    known: Option<Arc<HashedInput>>,
    same: usize,
    nodes: usize,
    digest: Digest,
    items: &[Value],
) -> Arc<HashedInput> {
    let (mut cuts, mut prefixes) = match known.filter(|_| same > 0) {
        Some(known) if same == known.cuts.len() && known.cuts[same - 1].nodes == nodes => {
            return known;
        }
        Some(known) => {
            let mut prefixes = (*known.prefixes).clone();
            prefixes.rewind(&known.cuts[same - 1].input);
            (known.cuts[..same].to_vec(), prefixes)
        }
        None => (
            Vec::new(),
            history::InputPrefixes::suffix(None, items.len()),
        ),
    };
    let new = &items[prefixes.len()..];
    History::extend_cached_input_hashes(&mut prefixes, new);
    cuts.push(Cut {
        nodes,
        digest,
        input: prefixes.end(),
    });
    Arc::new(HashedInput {
        cuts,
        prefixes: Arc::new(prefixes),
    })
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
    let prefix = request.input.extract(start..cut);
    // A marker in the text names its content by a hash, or is only text if the request has no spool.
    let has_spool = crate::payload::current().is_some_and(|payload| !payload.is_empty());
    // The encoder writes a request of another protocol by other rules, which depend on whether the
    // model takes cache markers.
    let key = policy_digest(&(
        "upstream_input",
        principal(target.auth),
        &target.auth.transforms,
        target.identity,
        target.channel_id,
        native,
        has_spool,
        upstream.capabilities.supports_explicit_cache_breakpoints,
        opening(&prefix),
    ));
    let known = cache::lookup::<HashedInput>(&key);
    let cuts = known.as_ref().map_or(&[][..], |known| &known.cuts);
    let (same, digest) = compare(cuts, &prefix);
    cache::record("upstream", same > 0);
    let nodes = prefix.nodes.len();
    let prefix = Request {
        input: prefix,
        native: native.then(|| Native::new(Protocol::Responses, Layout::default())),
        ..Request::default()
    };
    let mut items = encode_items(prefix, upstream, losses)?;
    let hashed = extend(known, same, nodes, digest, &items);
    cache::store(key, hashed.clone(), hashed.charge());

    let mut body = responses::encode_request(request, upstream, losses)?;
    if let Value::Array(rest) = body["input"].take() {
        items.extend(rest);
    }
    body["input"] = Value::Array(items);
    Ok((body, Some(hashed.prefixes.clone())))
}
