//! A conversation as a list whose entries stand on their own.
//!
//! A node names its message by number, which depends on everything in front of it. A unit holds the
//! message itself, so a conversation can be cut and joined between any two units.

use super::{CacheBreakpoint, Kind, Message, MessageId, Native, Node, Role, Sealed, Transcript};
use serde::ser::Serializer;
use serde::{Deserialize, Serialize};

/// A message with its nodes, or one node without a message.
#[derive(Debug, Deserialize)]
pub(crate) struct Unit {
    #[serde(default)]
    message: Option<Message>,
    nodes: Vec<Node>,
}

#[derive(Serialize)]
pub(crate) struct UnitRef<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<&'a Message>,
    #[serde(serialize_with = "unnumbered")]
    nodes: &'a [&'a Node],
}

/// Cuts a conversation into units. `nodes` are in their order, and `messages` those they name.
pub(crate) fn split<'a>(
    messages: &'a [Message],
    nodes: &'a [&'a Node],
) -> impl Iterator<Item = UnitRef<'a>> {
    nodes
        .chunk_by(|left, right| left.msg.is_some() && left.msg == right.msg)
        .map(|nodes| UnitRef {
            message: nodes[0].msg.and_then(|id| messages.get(id.0 as usize)),
            nodes,
        })
}

pub(crate) fn join(units: impl IntoIterator<Item = Unit>) -> Transcript {
    let mut whole = Transcript::default();
    for Unit { message, nodes } in units {
        let id = message.map(|message| {
            whole.messages.push(message);
            MessageId(whole.messages.len() as u32 - 1)
        });
        whole.nodes.extend(nodes.into_iter().map(|mut node| {
            node.msg = id;
            node
        }));
    }
    whole
}

/// A [`Node`] without the number of its message.
#[derive(Serialize)]
struct Unnumbered<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    id: &'a Option<String>,
    role: &'a Role,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache: &'a Option<CacheBreakpoint>,
    #[serde(skip_serializing_if = "Option::is_none")]
    signature: &'a Option<Sealed>,
    kind: &'a Kind,
    #[serde(skip_serializing_if = "Option::is_none")]
    native: &'a Option<Native>,
}

fn unnumbered<S: Serializer>(nodes: &[&Node], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(nodes.iter().map(|node| {
        let Node {
            id,
            msg: _,
            role,
            agent,
            cache,
            signature,
            kind,
            native,
        } = node;
        Unnumbered {
            id,
            role,
            agent,
            cache,
            signature,
            kind,
            native,
        }
    }))
}
