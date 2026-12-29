//! Reads the event that ends a stream, with the whole response in it.

use super::ORIGIN;
use super::items::{self, Item as Told, Side};
use super::repeats::missing;
use super::response::{read_end, read_head, take_output, waits_for_client};
use super::stream_decode::{Body, StreamDecoder, call_id};
use crate::urp::{Head, Kind, Native, Node, Reader, Role, Status, StreamedNode};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

impl StreamDecoder {
    pub(super) fn read_final(&mut self, event: &str, frame: &mut Reader) -> bool {
        let response = frame.take("response", |response| match response {
            Value::Object(response) => Ok(response),
            other => Err(other),
        });
        let mut response = Reader::new(response.unwrap_or_default());
        let head = read_head(&mut response);
        self.learn(head);
        self.start();
        let told = take_output(&mut response);
        let cut_short = event != "completed";
        let complete = told.is_some() && (self.discards || cut_short);
        let output = self.final_output(told.unwrap_or_default(), complete);
        let waits = output.iter().any(|entry| waits_for_client(&entry.node));
        let end = read_end(&mut response, Status::from(event.to_owned()), waits);
        // The layout belongs to the response, so that a client that wants no stream gets it too.
        self.assembly.head(Head {
            native: Some(Native::new(ORIGIN, response.finish())),
            ..self.head.clone()
        });
        self.assembly.done(output, end);
        true
    }

    /// Puts the output in the order of the final object. Unless that is `complete`, it gets the
    /// items that it leaves out, because some providers send an empty list there.
    fn final_output(&mut self, told: Vec<Value>, complete: bool) -> Vec<StreamedNode> {
        let mut rest: Vec<u64> = self.items.keys().copied().collect();
        let mut output: Vec<(u64, Vec<StreamedNode>)> = Vec::new();
        for (position, value) in (0..).zip(told) {
            let told = items::read(value, Side::Output);
            let known = self.claim(&told, position, &rest);
            let key = known.unwrap_or_else(|| self.free_key(&Reader::new(Map::new())));
            rest.retain(|other| *other != key);
            if known.is_none() {
                self.tell_item(key, told.clone());
            } else if self.items[&key].open {
                self.close_item(key, told.clone());
            }
            output.push((key, self.final_nodes(key, Some(told), complete)));
        }
        if !complete {
            for key in rest {
                let after = output.iter().position(|(other, _)| *other > key);
                let nodes = self.final_nodes(key, None, false);
                output.insert(after.unwrap_or(output.len()), (key, nodes));
            }
        }
        output.into_iter().flat_map(|(_, nodes)| nodes).collect()
    }

    /// The streamed item that an item of the final object continues. Some providers give it another
    /// id there.
    fn claim(&self, told: &Told, position: u64, free: &[u64]) -> Option<u64> {
        let (id, call_id) = match told {
            Told::Node(node) => (node.id.as_deref(), call_id(&node.kind)),
            Told::Message(message, _) => (message.id.as_deref(), None),
        };
        let same_kind = |key: &u64| match (&self.items[key].body, told) {
            (Body::Node(index), Told::Node(node)) => {
                missing(self.assembly.node(*index), &mut node.as_ref().clone()).is_some()
            }
            (Body::Message { .. }, Told::Message(..)) => true,
            _ => false,
        };
        let is_free = |key: &u64| free.contains(key) && same_kind(key);
        self.find_id(id, call_id.as_deref())
            .filter(is_free)
            .or_else(|| Some(position).filter(is_free))
    }

    /// The nodes of an item with the layouts of the final object.
    fn final_nodes(&self, key: u64, told: Option<Told>, complete: bool) -> Vec<StreamedNode> {
        match (&self.items[&key].body, told) {
            (Body::Node(index), told) => {
                let mut nodes = self.assembly.streamed([*index]);
                if let Some(Told::Node(told)) = told {
                    refine(&mut nodes[0].node, *told);
                }
                nodes
            }
            (Body::Message { id, parts, .. }, told) => {
                let told = match told {
                    Some(Told::Message(_, nodes)) => nodes,
                    _ => Vec::new(),
                };
                let mut told: BTreeMap<u64, Node> = (0..)
                    .zip(told)
                    .filter(|(_, node)| node.kind != Kind::Empty)
                    .collect();
                let mut nodes = BTreeMap::new();
                for (at, index) in parts {
                    let last = told.remove(at);
                    if complete && last.is_none() {
                        continue;
                    }
                    for mut entry in self.assembly.streamed([*index]) {
                        if let Some(last) = last.clone() {
                            refine(&mut entry.node, last);
                        }
                        nodes.insert(*at, entry);
                    }
                }
                let fresh = |(at, node)| (at, StreamedNode { index: None, node });
                nodes.extend(told.into_iter().map(fresh));
                if nodes.is_empty() {
                    let node = Node::new(Role::Assistant, Kind::Empty);
                    nodes.insert(0, StreamedNode { index: None, node });
                }
                let own = |mut entry: StreamedNode| {
                    entry.node.msg = Some(*id);
                    entry
                };
                nodes.into_values().map(own).collect()
            }
        }
    }
}

/// The final object can have other unknown members than the event that ended the node.
fn refine(node: &mut Node, last: Node) {
    if node.kind.shape() == last.kind.shape() {
        node.native = last.native;
    }
}
