//! Writes the event that ends a stream, with the whole response in it.

use super::repeats::missing;
use super::response::{self, item_status};
use super::stream_encode::{Body, Item, StreamEncoder};
use super::write::has_status;
use super::{ORIGIN, error};
use crate::urp::{
    ApiError, End, Kind, Message, Node, Status, StreamedNode, Unsupported,
    codec::adapt::join_reasoning,
    codec::value::{Object, Put},
};
use serde_json::{Map, Value};

impl StreamEncoder {
    pub(super) fn finish(
        &mut self,
        messages: Vec<Message>,
        mut output: Vec<StreamedNode>,
        mut end: End,
    ) -> Result<(), Unsupported> {
        if self.recipient.search_links
            && self.whole.is_none()
            && let Some(node) = super::links::block(output.iter().map(|entry| &entry.node))
        {
            output.push(StreamedNode { index: None, node });
        }
        let status = item_status(&end.status);
        let mut placed = Vec::with_capacity(output.len());
        let mut fresh = self.next_node;
        for StreamedNode { index, node } in output {
            let index = match index {
                Some(index) => index,
                // The client learns of a late node before the end.
                None => {
                    fresh += 1;
                    self.open(fresh, node.clone())?;
                    self.close(fresh, node.clone())?;
                    fresh
                }
            };
            // A paused search can have no result yet. End the item without reporting success.
            if super::search::separate(&node)
                && let Some(track) = self.nodes.get_mut(&index)
            {
                track.is_done = true;
            }
            placed.push((index, node));
        }
        self.settle(status)?;
        end.usage = end.usage.or(self.usage.take());
        self.write_final(messages, placed, end)
    }

    fn write_final(
        &mut self,
        messages: Vec<Message>,
        output: Vec<(u32, Node)>,
        end: End,
    ) -> Result<(), Unsupported> {
        let event = end.status.as_str().to_owned();
        let mut members = Map::new();
        members.put("response", self.final_response(messages, output, end)?);
        self.emit(&event, members);
        Ok(())
    }

    /// Writes the final object, around the layout of the one that the provider sent.
    pub(super) fn final_response(
        &mut self,
        messages: Vec<Message>,
        output: Vec<(u32, Node)>,
        end: End,
    ) -> Result<Object, Unsupported> {
        self.ended = true;
        // A provider can take an item back that the client already knows.
        let retracts = end.retracted && end.status != Status::Failed;
        let items = self.final_items(messages, output, item_status(&end.status), retracts)?;
        let head = std::mem::take(&mut self.head);
        let layout = self.whole.take();
        let (object, extra) = response::members(
            head,
            end,
            items,
            &self.recipient,
            layout.as_ref(),
            &mut self.losses,
        );
        let mut body = match layout {
            Some(layout) => layout.fill(object),
            None => {
                let mut body = std::mem::take(&mut self.controls);
                body.extend(object);
                body
            }
        };
        body.extend(extra);
        Ok(body)
    }

    /// The items of the final object, which are those that the client has seen.
    fn final_items(
        &mut self,
        mut messages: Vec<Message>,
        output: Vec<(u32, Node)>,
        status: &str,
        retracts: bool,
    ) -> Result<Vec<Value>, Unsupported> {
        // The nodes of each item with their positions in it.
        let mut groups: Vec<(usize, Vec<(u64, Node)>)> = Vec::new();
        for (index, mut node) in output {
            let own = node.msg.and_then(|id| self.messages.get(&id)).copied();
            let track = self.nodes.get(&index);
            let Some(item) = track.map(|track| track.item).or(own) else {
                continue;
            };
            let part = track.map_or(u64::MAX, |track| track.part);
            if let Some(track) = track.filter(|track| !track.native) {
                if super::search::separate(&node) || missing(&track.node, &mut node).is_none() {
                    // The client got it as something else, such as a summary as a text.
                    node = track.node.clone();
                }
                node.id.clone_from(&track.node.id);
                if let (Kind::ToolCall(held), Kind::ToolCall(call)) =
                    (&track.node.kind, &mut node.kind)
                {
                    call.call_id.clone_from(&held.call_id);
                }
            }
            for (carrier, held) in self.items.iter().enumerate() {
                if matches!(&held.body, Body::Carrier { of, .. } if *of == index) {
                    groups.push((carrier, Vec::new()));
                }
            }
            match groups.iter_mut().find(|(known, _)| *known == item) {
                Some((_, nodes)) => nodes.push((part, node)),
                None => groups.push((item, vec![(part, node)])),
            }
        }
        for (index, item) in self.items.iter().enumerate() {
            // A transform can empty a message that the client already knows.
            let empty = groups.iter().all(|(known, _)| *known != index);
            let keeps = !retracts && (self.changed || !item.native);
            if matches!(item.body, Body::Message { .. }) && empty && keeps {
                let after = |(other, _): &(usize, _)| self.items[*other].at > item.at;
                let after = groups.iter().position(after);
                groups.insert(after.unwrap_or(groups.len()), (index, Vec::new()));
            }
        }
        if self.whole.is_none() || self.changed {
            // The client has seen the items and their parts at these positions.
            groups.sort_by_key(|(item, _)| self.items[*item].at);
            for (_, nodes) in &mut groups {
                nodes.sort_by_key(|(part, _)| *part);
            }
        }
        let mut items = Vec::with_capacity(groups.len());
        let mut last = None;
        for (item, nodes) in groups {
            let nodes: Vec<Node> = nodes.into_iter().map(|(_, node)| node).collect();
            let Item {
                id, native, body, ..
            } = &mut self.items[item];
            let (id, native) = (id.clone(), *native);
            let (object, foreign) = match body {
                Body::Carrier { item, .. } => (std::mem::take(item), false),
                Body::Message { message, .. } => {
                    let named = self.messages.iter().find(|(_, held)| **held == item);
                    let named = named.map(|(id, _)| *id);
                    let own = nodes.first().and_then(|node| node.msg).or(named);
                    let source = own
                        .filter(|_| native)
                        .and_then(|id| messages.get_mut(id.0 as usize));
                    let mut message = std::mem::take(source.unwrap_or(message));
                    let foreign = message.native.is_none();
                    let object = if native {
                        self.native_message(message, nodes)?.unwrap_or_default()
                    } else {
                        message.id = id;
                        self.message_object(message, nodes)
                    };
                    (object, foreign)
                }
                Body::Nodes(_) => {
                    let Some(node) = join_reasoning(nodes).pop() else {
                        continue;
                    };
                    let foreign = node.layout(ORIGIN).is_none();
                    let object = match native && !foreign {
                        true => self.native_item(node)?.unwrap_or_default(),
                        false => self.item_object(node)?,
                    };
                    (object, foreign)
                }
            };
            if foreign && has_status(&object) {
                last = Some(items.len());
            }
            items.push(Value::Object(object));
        }
        if let Some(last) = last {
            items[last]["status"] = status.into();
        }
        Ok(items)
    }

    /// Ends a stream that broke. Once the client knows the response, it gets the response back as
    /// far as it came.
    pub(super) fn fail(&mut self, error: ApiError) -> Result<(), Unsupported> {
        if self.head.id.is_empty() {
            self.report(error);
            return Ok(());
        }
        // From here on, the output is no longer that of the provider.
        self.changed = true;
        let mut entries: Vec<(u32, Node)> = self
            .nodes
            .iter()
            .map(|(index, track)| (*index, track.node.clone()))
            .collect();
        entries.sort_unstable_by_key(|(index, _)| *index);
        let end = End {
            error: Some(error),
            ..End::new(Status::Failed)
        };
        self.write_final(Vec::new(), entries, end)
    }

    /// Writes an error without a response around it.
    pub(super) fn report(&mut self, error: ApiError) {
        self.ended = true;
        self.emit_as("error".to_owned(), error::write_frame(error, None));
    }
}
