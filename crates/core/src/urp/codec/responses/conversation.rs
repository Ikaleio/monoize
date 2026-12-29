//! Groups nodes into the `instructions` and the `input` of a request.
//!
//! A message of this protocol goes back as it came. The parts of any other message share one while
//! role, phase and agent stay the same. Every other node is an item of its own.

use super::write::{self, ItemWriter, Receiver};
use super::{ORIGIN, ids, parts};
use crate::urp::{
    Kind, Layout, Losses, Message, MessageId, Node, Phase, Place, Role, Shared, Spelling,
    Transcript, Unsupported,
    codec::adapt::{is_native, join_reasoning},
    codec::value::Object,
};
use serde_json::{Value, json};

pub(super) struct Conversation {
    pub instructions: Option<Value>,
    pub input: Option<Value>,
}

/// `layout` is that of the request, or `None` for a request of another protocol.
pub(super) fn write(
    mut transcript: Transcript,
    layout: Option<&Layout>,
    losses: &mut Losses,
) -> Result<Conversation, Unsupported> {
    super::search::join(&mut transcript.nodes);
    let native: Vec<bool> = transcript
        .nodes
        .iter()
        .map(|node| is_native(&transcript, node, ORIGIN))
        .collect();
    let expired: Vec<bool> = (0..transcript.messages.len() as u32)
        .map(|id| transcript.is_expired(MessageId(id)))
        .collect();
    let Transcript { messages, nodes } = transcript;
    let bare = matches!(nodes.as_slice(), [.., node] if node.msg.is_none());
    let mut top = Vec::new();
    let mut writer = Writer::new(messages, Receiver::Provider, losses);
    for (mut node, native) in nodes.into_iter().map(Shared::into_inner).zip(native) {
        let source = node.msg.map(|id| id.0 as usize);
        let instruction = source.is_some_and(|id| writer.messages[id].place == Place::Instructions);
        if !native
            && !instruction
            && node.role == Role::System
            && source.is_some_and(|id| {
                writer.messages[id]
                    .native
                    .as_ref()
                    .is_some_and(|n| n.origin() == crate::urp::Protocol::Messages)
            })
        {
            node.role = Role::Developer;
        }
        if instruction && layout.is_some() {
            top.push((node, native));
        } else if native || !source.is_some_and(|id| expired[id]) {
            writer.push(node, native)?;
        }
    }
    let mut input = writer.finish()?;
    let spelling = |member| layout.and_then(|layout| layout.spelling(member)).cloned();
    let input = match input.as_mut_slice() {
        [item]
            if bare
                && spelling("input") == Some(Spelling::Plain)
                && item["content"].is_string() =>
        {
            Some(item["content"].take())
        }
        [] if layout.is_some() => None,
        _ => Some(Value::Array(input)),
    };
    Ok(Conversation {
        instructions: writer.instructions(top, spelling("instructions"))?,
        input,
    })
}

/// Writes the output of a response. `status` is that of the item which came last.
pub(super) fn write_output(
    mut output: Transcript,
    receiver: Receiver<'_>,
    status: &str,
    losses: &mut Losses,
) -> Result<Vec<Value>, Unsupported> {
    output.nodes = join_reasoning(output.nodes);
    super::search::join(&mut output.nodes);
    let native: Vec<bool> = output
        .nodes
        .iter()
        .map(|node| is_native(&output, node, ORIGIN))
        .collect();
    let Transcript { messages, nodes } = output;
    let mut writer = Writer::new(messages, receiver, losses);
    for (node, native) in nodes.into_iter().map(Shared::into_inner).zip(native) {
        writer.push(node, native)?;
    }
    let mut items = writer.finish()?;
    if let Some(last) = writer.last {
        items[last]["status"] = status.into();
    }
    Ok(items)
}

/// What tells whether a part belongs to the open message.
#[derive(Debug, PartialEq)]
pub(super) struct Border {
    /// Only a message of this protocol keeps its own borders.
    pub message: Option<MessageId>,
    pub role: Role,
    pub phase: Option<Phase>,
    pub agent: Option<String>,
}

struct Writer<'a> {
    messages: Vec<Shared<Message>>,
    items: ItemWriter<'a>,
    written: Vec<Value>,
    open: Option<(Border, Vec<Node>)>,
    /// The last item that got its status here.
    last: Option<usize>,
}

impl<'a> Writer<'a> {
    fn new(messages: Vec<Shared<Message>>, receiver: Receiver<'a>, losses: &'a mut Losses) -> Self {
        Self {
            messages,
            items: ItemWriter { receiver, losses },
            written: Vec::new(),
            open: None,
            last: None,
        }
    }

    fn push(&mut self, mut node: Node, native: bool) -> Result<(), Unsupported> {
        if node.layout(ORIGIN).is_none()
            && let Kind::ToolResult(result) = &mut node.kind
            && result.call_id.is_none()
        {
            // Context that a client labels as tool output has no call to answer.
            for mut part in std::mem::take(&mut result.output) {
                part.role = Role::User;
                self.push(part, false)?;
            }
            return Ok(());
        }
        let own = node.layout(ORIGIN).is_some();
        // State without its node would come back with the wrong one.
        let left_out = matches!(node.kind, Kind::BuiltinCall(_) | Kind::BuiltinResult(_));
        let carrier = match node.signature.take_if(|_| !own) {
            Some(signature) if !left_out => self.items.carrier(signature),
            _ => None,
        };
        if carrier.is_some() && matches!(node.kind, Kind::ToolCall(_)) {
            self.close()?;
            self.add(carrier, false);
            return self.push_node(node, native, own);
        }
        self.push_node(node, native, own)?;
        if carrier.is_some() {
            self.close()?;
            self.add(carrier, false);
        }
        Ok(())
    }

    fn push_node(&mut self, node: Node, native: bool, own: bool) -> Result<(), Unsupported> {
        if !parts::is_part(&node) {
            // What the client does not get cannot come between two parts either.
            if let Some(written) = self.items.item(node)? {
                self.close()?;
                self.add(Some(written), own);
            }
            return Ok(());
        }
        let message = node.msg.and_then(|id| self.messages.get(id.0 as usize));
        let border = Border {
            message: node.msg.filter(|_| native),
            role: node.role.clone(),
            phase: message.and_then(|message| message.phase.clone()),
            agent: node.agent.clone(),
        };
        // Each instruction of another protocol stays a message of its own.
        let instruction = !native && matches!(node.role, Role::System | Role::Developer);
        match &mut self.open {
            Some((open, nodes)) if *open == border && !instruction => nodes.push(node),
            _ => {
                self.close()?;
                self.open = Some((border, vec![node]));
            }
        }
        Ok(())
    }

    /// Adds an item. A client also needs the members that only a provider can leave out.
    fn add(&mut self, item: Option<Object>, native: bool) {
        let Some(mut item) = item else { return };
        match self.items.receiver {
            Receiver::Provider => ids::settle(&mut item),
            Receiver::Client(_) if native => {}
            Receiver::Client(_) => {
                write::identify(&mut item);
                if write::has_status(&item) {
                    item.entry("status").or_insert("completed".into());
                    self.last = Some(self.written.len());
                }
            }
        }
        self.written.push(Value::Object(item));
    }

    fn finish(&mut self) -> Result<Vec<Value>, Unsupported> {
        self.close()?;
        Ok(std::mem::take(&mut self.written))
    }

    /// Writes top-level instructions, as one text unless they hold more than that.
    fn instructions(
        &mut self,
        nodes: Vec<(Node, bool)>,
        spelling: Option<Spelling>,
    ) -> Result<Option<Value>, Unsupported> {
        if nodes.is_empty() {
            return Ok(None);
        }
        let texts = nodes
            .iter()
            .all(|(node, native)| !native && matches!(node.kind, Kind::Text(_)));
        if texts && spelling != Some(Spelling::List) {
            let texts = nodes.into_iter().filter_map(|(node, _)| match node.kind {
                Kind::Text(text) => Some(text.text),
                _ => None,
            });
            let whole = texts.reduce(|whole, text| format!("{whole}\n\n{text}"));
            return Ok(whole.map(Value::String));
        }
        if spelling == Some(Spelling::Plain) {
            // A string that a rule split, for example into text and images.
            let mut parts = Vec::with_capacity(nodes.len());
            for (node, _) in nodes {
                parts::write(node, &mut parts, self.items.losses)?;
            }
            let message = json!({"type": "message", "role": "developer", "content": parts});
            return Ok(Some(Value::Array(vec![message])));
        }
        for (node, native) in nodes {
            if native {
                self.push(node, true)?;
            } else {
                self.close()?;
                parts::write(node, &mut self.written, self.items.losses)?;
            }
        }
        Ok(Some(Value::Array(self.finish()?)))
    }

    fn close(&mut self) -> Result<(), Unsupported> {
        let Some((border, nodes)) = self.open.take() else {
            return Ok(());
        };
        let source = border
            .message
            .and_then(|id| self.messages.get_mut(id.0 as usize));
        let message = match source {
            // A transform can tear a message apart. The rest of it keeps only the phase.
            Some(source) => {
                let rest = Message {
                    phase: source.phase.clone(),
                    ..Message::default()
                };
                std::mem::replace(source, rest.into()).into_inner()
            }
            None => Message {
                phase: border.phase,
                ..Message::default()
            },
        };
        let native = message.native.is_some();
        let written = self.items.message(message, nodes)?;
        self.add(written, native);
        Ok(())
    }
}
