//! Groups nodes into `systemInstruction` and `contents`.
//!
//! A content of this protocol goes back as it came. All other nodes follow the rules of the
//! provider: parts of one role share a content, instructions come before the conversation, and
//! results stand in the order of their calls.

use super::names::fill;
use super::request::role;
use super::write::{Receiver, expand, part};
use super::{ORIGIN, unsupported};
use crate::urp::{
    Kind, Layout, Losses, Media, MediaUse, Medium, Message, MessageId, Node, Owner, Place,
    Reasoning, Role, Sealed, Shared, Spelling, Transcript, Unsupported,
    codec::adapt::is_native,
    codec::value::{Object, Put},
};
use serde_json::{Map, Value};
use std::collections::HashMap;

/// The provider accepts this in place of the signature that a call of another provider lacks.
const NO_SIGNATURE: &str = "skip_thought_signature_validator";

pub(super) struct Conversation {
    pub system: Option<Value>,
    pub contents: Vec<Value>,
}

/// `sign` tells whether the model rejects calls without a signature.
pub(super) fn write(
    transcript: Transcript,
    receiver: Receiver<'_>,
    sign: bool,
    losses: &mut Losses,
) -> Result<Conversation, Unsupported> {
    let native: Vec<bool> = transcript
        .nodes
        .iter()
        .map(|node| is_native(&transcript, node, ORIGIN))
        .collect();
    let expired: Vec<bool> = (0..transcript.messages.len() as u32)
        .map(|id| transcript.is_expired(MessageId(id)))
        .collect();
    let Transcript {
        mut messages,
        nodes,
    } = transcript;
    let mut nodes: Vec<(Node, bool)> = nodes
        .into_iter()
        .map(Shared::into_inner)
        .zip(native)
        .collect();
    nodes.retain(|(node, native)| *native || !node.msg.is_some_and(|id| expired[id.0 as usize]));
    arrange_edit(&mut nodes);
    name_results(&mut nodes);
    order_results(&mut nodes);
    let nodes = bind_signatures(nodes);

    let mut writer = Writer {
        receiver,
        sign,
        losses,
        system: None,
        contents: Vec::new(),
        open: None,
    };
    let mut run: Vec<Node> = Vec::new();
    let mut nodes = nodes.into_iter().peekable();
    while let Some((node, native)) = nodes.next() {
        let place = |node: &Node| {
            let message = messages.get(node.msg?.0 as usize);
            message.map(|message| message.place)
        };
        if !native {
            match place(&node) {
                Some(Place::Instructions) => writer.push_system(vec![node])?,
                _ => writer.push(node)?,
            }
            continue;
        }
        let msg = node.msg;
        run.push(node);
        if nodes.peek().is_some_and(|(next, _)| next.msg == msg) {
            continue;
        }
        let message = msg
            .and_then(|id| messages.get_mut(id.0 as usize))
            .map(|message| std::mem::take(message).into_inner())
            .unwrap_or_default();
        writer.push_native(message, std::mem::take(&mut run))?;
    }
    writer.close();
    Ok(Conversation {
        system: writer.system.map(|(layout, parts)| {
            let mut object = Map::new();
            if !parts.is_empty() {
                object.put("parts", parts);
            }
            Value::Object(fill(layout, object))
        }),
        contents: writer.contents,
    })
}

/// Arranges an edit with a mask as the provider documents it: the picture, the mask, the prompt.
/// Other providers put the prompt first, and take the first picture as the one to edit.
fn arrange_edit(nodes: &mut [(Node, bool)]) {
    let in_turn = |(node, native): &(Node, bool)| {
        !native && node.role == Role::User && matches!(node.kind, Kind::Text(_) | Kind::Media(_))
    };
    for turn in nodes.chunk_by_mut(|left, right| in_turn(left) && in_turn(right)) {
        let has = |purpose| {
            let mut images = turn.iter().filter_map(|(node, _)| image(&node.kind));
            images.any(|image| image.purpose == purpose)
        };
        if !in_turn(&turn[0]) || !has(MediaUse::EditMaskWhite) {
            continue;
        }
        if !has(MediaUse::EditBase) {
            let mut kinds = turn.iter_mut().map(|(node, _)| &mut node.kind);
            let base = kinds.find_map(|kind| match kind {
                Kind::Media(media)
                    if media.medium == Medium::Image && media.purpose == MediaUse::Content =>
                {
                    Some(media)
                }
                _ => None,
            });
            if let Some(base) = base {
                base.purpose = MediaUse::EditBase;
            }
        }
        turn.sort_by_key(|(node, _)| image(&node.kind).is_none());
    }
}

fn image(kind: &Kind) -> Option<&Media> {
    match kind {
        Kind::Media(media) if media.medium == Medium::Image => Some(media),
        _ => None,
    }
}

/// Gives each foreign result the name of its call, which the provider requires.
fn name_results(nodes: &mut [(Node, bool)]) {
    let mut names: HashMap<String, String> = HashMap::new();
    for (node, native) in nodes {
        match &mut node.kind {
            Kind::ToolCall(call) => {
                if let Some(id) = &call.call_id {
                    names.insert(id.clone(), call.name.clone());
                }
            }
            Kind::ToolResult(result) if !*native && result.name.is_none() => {
                let id = result.call_id.as_ref();
                let name = id.map(|id| names.get(id).unwrap_or(id));
                result.name = name.cloned();
            }
            _ => {}
        }
    }
}

fn order_results(nodes: &mut [(Node, bool)]) {
    let mut calls: HashMap<String, usize> = HashMap::new();
    for (node, _) in nodes.iter() {
        if let Kind::ToolCall(call) = &node.kind
            && let Some(id) = &call.call_id
        {
            let next = calls.len();
            calls.entry(id.clone()).or_insert(next);
        }
    }
    let place = |(node, native): &(Node, bool)| match &node.kind {
        Kind::ToolResult(result) if !native => calls.get(result.call_id.as_ref()?).copied(),
        _ => None,
    };
    for run in nodes.chunk_by_mut(|left, right| place(left).is_some() && place(right).is_some()) {
        run.sort_by_key(place);
    }
}

/// Puts signatures back on the nodes that they came from. A client without a member for one got it
/// as a thought without text, in front of a call and behind anything else. State that came alone
/// gets a part of its own again.
fn bind_signatures(nodes: Vec<(Node, bool)>) -> Vec<(Node, bool)> {
    let mut bound: Vec<(Node, bool)> = Vec::with_capacity(nodes.len());
    let mut nodes = nodes.into_iter().peekable();
    while let Some((mut node, native)) = nodes.next() {
        if native {
            bound.push((node, native));
            continue;
        }
        if let Some(sealed) = node.take_lone_state(ORIGIN) {
            bound.extend([(node, native), (lone_part(sealed), native)]);
            continue;
        }
        let Some(sealed) = carried(&mut node) else {
            bound.push((node, native));
            continue;
        };
        let call = nodes.peek_mut().map(|(next, _)| next);
        let call = call.filter(|next| matches!(next.kind, Kind::ToolCall(_)));
        let owner = call.filter(|call| call.signature.is_none()).or_else(|| {
            let (last, _) = bound.last_mut()?;
            let signs = matches!(last.kind, Kind::Text(_) | Kind::Refusal(_) | Kind::Media(_));
            (signs && last.role == Role::Assistant && last.signature.is_none()).then_some(last)
        });
        match owner {
            Some(owner) => owner.signature = Some(sealed),
            None => bound.push((lone_part(sealed), native)),
        }
    }
    bound
}

fn lone_part(sealed: Sealed) -> Node {
    let mut node = Node::text(Role::Assistant, "");
    node.signature = Some(sealed);
    node
}

/// Takes the state out of a thought that only carries it.
fn carried(node: &mut Node) -> Option<Sealed> {
    let Kind::Reasoning(Reasoning {
        text,
        summary,
        sealed,
        ..
    }) = &mut node.kind
    else {
        return None;
    };
    let silent = text
        .iter()
        .chain(summary.iter())
        .all(|part| part.text.is_empty());
    sealed.take_if(|sealed| silent && sealed.origin == ORIGIN)
}

struct Writer<'a> {
    receiver: Receiver<'a>,
    sign: bool,
    losses: &'a mut Losses,
    system: Option<(Layout, Vec<Value>)>,
    contents: Vec<Value>,
    /// The content that takes further parts, and its role.
    open: Option<(&'static str, Vec<Value>)>,
}

impl Writer<'_> {
    fn push_native(&mut self, message: Message, nodes: Vec<Node>) -> Result<(), Unsupported> {
        let layout = message.native.and_then(|native| native.into_layout(ORIGIN));
        let layout = layout.unwrap_or_default();
        if message.place == Place::Instructions {
            self.push_system(nodes)?;
            if let Some((held, _)) = &mut self.system {
                *held = layout;
            }
            return Ok(());
        }
        self.close();
        let owner = match nodes.first().map(|node| &node.role) {
            Some(Role::Tool) | None => Role::User,
            Some(role) => role.clone(),
        };
        let mut object = Map::new();
        if layout.is_typed("role") || owner != Role::User {
            let token = layout.token("role", |name| role(name) == owner);
            object.put("role", token.unwrap_or(role_name(&owner)));
        }
        let mut parts = self.parts(nodes)?;
        if layout.spelling("parts") == Some(&Spelling::Plain) && parts.len() == 1 {
            object.put("parts", parts.remove(0));
        } else if !parts.is_empty() {
            object.put("parts", parts);
        }
        self.contents.push(Value::Object(fill(layout, object)));
        Ok(())
    }

    fn parts(&mut self, nodes: Vec<Node>) -> Result<Vec<Value>, Unsupported> {
        let mut parts = Vec::with_capacity(nodes.len());
        for node in nodes {
            parts.extend(part(node, self.receiver, self.losses)?);
        }
        Ok(parts)
    }

    fn push_system(&mut self, nodes: Vec<Node>) -> Result<(), Unsupported> {
        for node in &nodes {
            if node.role == Role::Developer {
                self.losses.add(Owner::Node, None, "role");
            }
            if matches!(node.kind, Kind::Media(_)) && node.layout(ORIGIN).is_none() {
                return Err(unsupported("media in the instructions"));
            }
        }
        let parts = self.parts(nodes)?;
        let (_, held) = self.system.get_or_insert_default();
        held.extend(parts);
        Ok(())
    }

    fn push(&mut self, mut node: Node) -> Result<(), Unsupported> {
        let role = match &node.role {
            Role::Assistant => "model",
            Role::User | Role::Tool => "user",
            Role::System | Role::Developer if self.contents.is_empty() && self.open.is_none() => {
                return self.push_system(vec![node]);
            }
            Role::System | Role::Developer => {
                // Moving a later instruction into systemInstruction would change every earlier
                // turn and invalidate the cached prefix. Only the initial instructions belong there.
                if matches!(node.kind, Kind::Empty) {
                    return Ok(());
                }
                let Kind::Text(text) = &node.kind else {
                    return Err(unsupported("non-text instructions in the middle"));
                };
                let role = node.role.as_str();
                node.set_text(format!(
                    "<{role}-reminder>\n{}\n</{role}-reminder>",
                    text.text
                ));
                self.losses.add(Owner::Node, None, "role");
                "user"
            }
            Role::Other(_) => return Err(unsupported("a message with an unknown role")),
        };
        match node.kind {
            // Context that a client labels as tool output has no call to answer.
            Kind::ToolResult(result) if result.name.is_none() => {
                for mut part in result.output {
                    part.role = Role::User;
                    self.push(part)?;
                }
                Ok(())
            }
            Kind::Media(media) => {
                for node in expand(*media, node.role, node.signature) {
                    self.push_part(role, node)?;
                }
                Ok(())
            }
            kind => self.push_part(role, Node { kind, ..node }),
        }
    }

    fn push_part(&mut self, role: &'static str, node: Node) -> Result<(), Unsupported> {
        let Some(value) = part(node, self.receiver, self.losses)? else {
            return Ok(());
        };
        if self.open.as_ref().is_some_and(|(open, _)| *open != role) {
            self.close();
        }
        let (_, parts) = self.open.get_or_insert_with(|| (role, Vec::new()));
        parts.push(value);
        Ok(())
    }

    fn close(&mut self) {
        let Some((role, mut parts)) = self.open.take() else {
            return;
        };
        // One step has one signature, on its first call.
        let call = parts
            .iter_mut()
            .find(|part| part.get("functionCall").is_some());
        if let Some(Value::Object(call)) = call.filter(|_| self.sign)
            && !call.contains_key("thoughtSignature")
        {
            call.put("thoughtSignature", NO_SIGNATURE);
        }
        let mut object = Object::new();
        object.put("role", role);
        object.put("parts", parts);
        self.contents.push(Value::Object(object));
    }
}

fn role_name(owner: &Role) -> &str {
    match owner {
        Role::Assistant => "model",
        owner => owner.as_str(),
    }
}
