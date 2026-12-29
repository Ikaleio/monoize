//! Writes the output items of a stream, from their start to their end.

use super::conversation::Border;
use super::events::{self, arguments_of};
use super::stream_encode::{Body, Item, StreamEncoder};
use super::write::{has_status, identify};
use super::{ORIGIN, media, new_id, type_of, typed};
use crate::urp::{
    Kind, Message, MessageId, Node, Phase, Role, Unsupported,
    codec::adapt::join_reasoning,
    codec::value::{Object, Put},
};
use serde_json::{Map, Value, json};

impl StreamEncoder {
    pub(super) fn open_own_message(
        &mut self,
        id: MessageId,
        message: Message,
    ) -> Result<(), Unsupported> {
        let own = message
            .native
            .as_ref()
            .is_some_and(|native| native.origin() == ORIGIN);
        if !own {
            self.phases.extend(message.phase.map(|phase| (id, phase)));
            return Ok(());
        }
        self.settle("completed")?;
        let item = self.open_message(None, message);
        self.messages.insert(id, item);
        Ok(())
    }

    /// Ends the items of other protocols whose nodes are all done. Until something else starts,
    /// another part or the state of a thought may follow.
    pub(super) fn settle(&mut self, status: &str) -> Result<(), Unsupported> {
        self.close_complete(status, |body| match body {
            Body::Message { border, .. } => border.is_some(),
            _ => true,
        })
    }

    /// Also ends the messages of this protocol, because an item comes between their parts. What
    /// still follows gets a message of its own, so that the output keeps the order of the answer.
    pub(super) fn tear(&mut self) -> Result<(), Unsupported> {
        self.close_complete("completed", |_| true)
    }

    fn close_complete(
        &mut self,
        status: &str,
        wanted: impl Fn(&Body) -> bool,
    ) -> Result<(), Unsupported> {
        for item in 0..self.items.len() {
            let Item { done, body, .. } = &self.items[item];
            let nodes = match body {
                Body::Message { nodes, .. } | Body::Nodes(nodes) if !done && wanted(body) => nodes,
                _ => continue,
            };
            let is_done = |index| self.nodes.get(index).is_some_and(|track| track.is_done);
            if nodes.is_empty() || !nodes.iter().all(is_done) {
                continue;
            }
            match body {
                Body::Message { .. } => self.close_message(item, Some(status)),
                _ => self.close_item(item)?,
            }
        }
        Ok(())
    }

    fn open_message(&mut self, border: Option<Border>, message: Message) -> usize {
        let id = message.id.clone().unwrap_or_else(|| new_id("msg"));
        let mut object = typed("message");
        object.put("id", id.as_str());
        object.put("status", "in_progress");
        object.put("role", Role::Assistant.as_str());
        object.put("content", Vec::<Value>::new());
        object.put_some("phase", message.phase.as_ref().map(Phase::as_str));
        let agent = border.as_ref().and_then(|border| border.agent.as_deref());
        object.put_some("agent", agent.map(|name| json!({"agent_name": name})));
        let item = self.add_item(
            id,
            Body::Message {
                border,
                message,
                nodes: Vec::new(),
            },
        );
        self.item_frame(events::ITEM_ADDED, item, object);
        item
    }

    /// The message for a part: its own one, or the last item while nothing sets them apart.
    pub(super) fn message_for(&mut self, node: &Node) -> Result<usize, Unsupported> {
        self.close_complete("completed", |body| matches!(body, Body::Nodes(_)))?;
        if let Some(id) = node.msg
            && let Some(item) = self.messages.get(&id)
        {
            let phase = match &self.items[*item] {
                Item {
                    done: true,
                    body: Body::Message { message, .. },
                    ..
                } => message.phase.clone(),
                _ => return Ok(*item),
            };
            // Something tore the message apart, so the rest of it needs one of its own.
            let rest = Message {
                phase,
                ..Message::default()
            };
            let item = self.open_message(None, rest);
            self.messages.insert(id, item);
            return Ok(item);
        }
        let wanted = Border {
            message: None,
            role: Role::Assistant,
            phase: node.msg.and_then(|id| self.phases.get(&id)).cloned(),
            agent: node.agent.clone(),
        };
        if let Some(Item {
            done: false,
            body:
                Body::Message {
                    border: Some(border),
                    ..
                },
            ..
        }) = self.items.last()
            && *border == wanted
        {
            return Ok(self.items.len() - 1);
        }
        self.settle("completed")?;
        let message = Message {
            phase: wanted.phase.clone(),
            ..Message::default()
        };
        Ok(self.open_message(Some(wanted), message))
    }

    /// `status` is that of a message whose provider did not end it itself.
    pub(super) fn close_message(&mut self, item: usize, status: Option<&str>) {
        let Body::Message { message, .. } = &self.items[item].body else {
            return;
        };
        let mut message = message.clone();
        message.id.clone_from(&self.items[item].id);
        let nodes = self.nodes_of(item);
        let mut object = self.message_object(message, nodes);
        object.put_some("status", status);
        self.items[item].done = true;
        self.item_frame(events::ITEM_DONE, item, object);
    }

    /// The nodes of an item, which stay here in case the response fails later.
    pub(super) fn nodes_of(&self, item: usize) -> Vec<Node> {
        let nodes: &[u32] = match &self.items[item].body {
            Body::Message { nodes, .. } | Body::Nodes(nodes) => nodes,
            Body::Carrier { .. } => &[],
        };
        let tracks = nodes.iter().filter_map(|index| self.nodes.get(index));
        tracks.map(|track| track.node.clone()).collect()
    }

    /// Writes a message with an id and a status, also when it has lost all of its parts.
    pub(super) fn message_object(&mut self, message: Message, nodes: Vec<Node>) -> Object {
        let id = message.id.clone();
        // The parts were written before, so they fit the protocol.
        let written = self.writer().message(message, nodes).ok().flatten();
        let mut object = written.unwrap_or_else(|| {
            let mut object = typed("message");
            object.put_some("id", id);
            object.put("role", "assistant");
            object.put("content", Vec::<Value>::new());
            object
        });
        identify(&mut object);
        object.entry("status").or_insert_with(|| "completed".into());
        object
    }

    pub(super) fn close_own_message(&mut self, id: MessageId, message: Message) {
        let Some(item) = self.messages.get(&id).copied() else {
            return;
        };
        if !self.items[item].done {
            if let Body::Message { message: held, .. } = &mut self.items[item].body {
                *held = message;
            }
            self.close_message(item, None);
        }
    }

    pub(super) fn open_item(&mut self, index: u32, mut node: Node) -> Result<(), Unsupported> {
        let mut object = match &node.kind {
            Kind::Reasoning(_) => {
                let mut object = typed("reasoning");
                object.put_some("id", node.id.as_deref());
                object.put("summary", Vec::<Value>::new());
                object
            }
            Kind::Media(_) => {
                let mut object = media::no_image();
                object.put_some("id", node.id.as_deref());
                object
            }
            _ => self.writer().item(node.clone())?.unwrap_or_default(),
        };
        if let Kind::ToolCall(call) = &node.kind
            && let Some(words) = arguments_of(&node.kind)
            && call.arguments.is_none()
        {
            object.put(words.whole, "");
        }
        identify(&mut object);
        if has_status(&object) || object.contains_key("status") {
            object.put("status", "in_progress");
        }
        let named = |key| object.get(key).and_then(Value::as_str).map(str::to_owned);
        node.id = named("id");
        if let Kind::ToolCall(call) = &mut node.kind {
            call.call_id = named("call_id");
        }
        let id = node.id.clone().unwrap_or_default();
        let item = self.add_item(id, Body::Nodes(Vec::new()));
        self.track(index, node, item);
        let draws = type_of(&object) == "image_generation_call";
        let searches = type_of(&object) == "web_search_call";
        if searches {
            object.put("status", "in_progress");
            object.shift_remove("action");
            object.shift_remove("results");
        }
        self.item_frame(events::ITEM_ADDED, item, object);
        if searches {
            self.node_frame("web_search_call.in_progress", index, Map::new());
            self.node_frame("web_search_call.searching", index, Map::new());
        }
        if draws {
            for step in ["in_progress", "generating"] {
                self.node_frame(&format!("{}.{step}", events::DRAWING), index, Map::new());
            }
        }
        Ok(())
    }

    /// Writes state that the protocol has no member for as an item next to the node.
    pub(super) fn carry(&mut self, of: u32, node: &mut Node) {
        if node.layout(ORIGIN).is_some() {
            return;
        }
        let Some(signature) = node.signature.take() else {
            return;
        };
        let Some(mut item) = self.writer().carrier(signature) else {
            return;
        };
        identify(&mut item);
        let id = item.get("id").and_then(Value::as_str).unwrap_or_default();
        let id = id.to_owned();
        let body = Body::Carrier {
            of,
            item: item.clone(),
        };
        let at = self.add_item(id, body);
        self.items[at].done = true;
        let mut started = item.clone();
        started.shift_remove("encrypted_content");
        self.item_frame(events::ITEM_ADDED, at, started);
        self.item_frame(events::ITEM_DONE, at, item);
    }

    /// The thought that a node continues.
    pub(super) fn thought_before(&self, node: &Node) -> Option<usize> {
        if !matches!(&node.kind, Kind::Reasoning(thought) if thought.continues) {
            return None;
        }
        self.items.iter().rposition(|item| {
            let first = match &item.body {
                Body::Nodes(nodes) if !item.done => nodes.first(),
                _ => None,
            };
            let first = first.and_then(|index| self.nodes.get(index));
            first.is_some_and(|track| matches!(track.node.kind, Kind::Reasoning(_)))
        })
    }

    pub(super) fn close_item(&mut self, item: usize) -> Result<(), Unsupported> {
        let index = match &self.items[item].body {
            Body::Nodes(nodes) => nodes.first().copied(),
            _ => None,
        };
        let node = join_reasoning(self.nodes_of(item)).pop();
        let (Some(index), Some(mut node)) = (index, node) else {
            return Ok(());
        };
        if arguments_of(&node.kind).is_some() {
            self.tell_words(index);
        }
        if matches!(&node.kind, Kind::Media(_)) {
            self.node_frame(&format!("{}.completed", events::DRAWING), index, Map::new());
        }
        let late = node
            .signature
            .take_if(|_| !matches!(node.kind, Kind::ToolCall(_)));
        let object = self.item_object(node)?;
        if type_of(&object) == "web_search_call"
            && object
                .get("status")
                .is_some_and(|status| status == "completed")
        {
            self.node_frame("web_search_call.completed", index, Map::new());
        }
        self.items[item].done = true;
        self.item_frame(events::ITEM_DONE, item, object);
        if late.is_some() {
            let mut holder = Node::new(Role::Assistant, Kind::Empty);
            holder.signature = late;
            self.carry(index, &mut holder);
        }
        Ok(())
    }

    pub(super) fn item_object(&mut self, node: Node) -> Result<Object, Unsupported> {
        let mut object = self.writer().item(node)?.unwrap_or_default();
        identify(&mut object);
        if has_status(&object) {
            object.entry("status").or_insert_with(|| "completed".into());
        }
        Ok(object)
    }

    /// Writes the summary of another protocol, which is only known now: the encrypted form, or
    /// else the readable one as a message.
    pub(super) fn close_compaction(&mut self, index: u32, node: Node) -> Result<(), Unsupported> {
        let Kind::Compaction(compaction) = &node.kind else {
            return Ok(());
        };
        if compaction.sealed.is_some() {
            self.tear()?;
            self.open_item(index, node)?;
            return self.close_item(self.items.len() - 1);
        }
        let Some(summary) = &compaction.summary else {
            return Ok(());
        };
        let mut text = Node::text(Role::Assistant, summary.as_str());
        text.signature = node.signature;
        self.settle("completed")?;
        self.open(index, text.clone())?;
        self.close(index, text)?;
        // What follows is no part of the summary.
        self.settle("completed")
    }
}
