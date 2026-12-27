//! Groups nodes into the `system` member and the `messages` list.
//!
//! A message of this protocol goes back as it came. The nodes of any other one follow the rules of
//! this protocol: blocks of one role share a message, and tool results open a user message.
//! Instructions in the middle of a conversation are a system message. The provider rejects one in
//! front of a user message, so they become a reminder inside of that message.

use super::ORIGIN;
use super::write::{Side, block, content, unsupported};
use crate::urp::{
    Effort, Kind, Losses, Message, MessageId, Node, Place, Role, Shared, Spelling, Transcript,
    Unsupported,
    codec::adapt::is_native,
    codec::value::{Object, Put},
};
use serde_json::{Map, Value};

pub(super) struct Conversation {
    pub system: Option<Value>,
    pub messages: Vec<Value>,
}

/// `system` is how the request wrote its own `system` member.
pub(super) fn write(
    transcript: Transcript,
    system: Option<&Spelling>,
    losses: &mut Losses,
) -> Result<Conversation, Unsupported> {
    let native: Vec<bool> = transcript
        .nodes
        .iter()
        .map(|node| is_native(&transcript, node, ORIGIN) || is_top(&transcript, node))
        .collect();
    let expired: Vec<bool> = (0..transcript.messages.len() as u32)
        .map(|id| transcript.is_expired(MessageId(id)))
        .collect();
    let Transcript {
        mut messages,
        nodes,
    } = transcript;
    let mut writer = Writer {
        losses,
        system: Vec::new(),
        messages: Vec::new(),
        open: None,
        reminders: Vec::new(),
    };
    let mut run: Vec<Node> = Vec::new();
    let mut nodes = nodes
        .into_iter()
        .map(Shared::into_inner)
        .zip(native)
        .peekable();
    while let Some((node, native)) = nodes.next() {
        if !native {
            if !node.msg.is_some_and(|id| expired[id.0 as usize]) {
                writer.push(node)?;
            }
            continue;
        }
        let msg = node.msg;
        run.push(node);
        if nodes
            .peek()
            .is_some_and(|(next, native)| *native && next.msg == msg)
        {
            continue;
        }
        let message = msg
            .and_then(|id| messages.get_mut(id.0 as usize))
            .map(|message| std::mem::take(message).into_inner())
            .unwrap_or_default();
        writer.push_native(message, std::mem::take(&mut run))?;
    }
    writer.finish(system)
}

/// Top-level instructions have one form in every protocol.
fn is_top(transcript: &Transcript, node: &Node) -> bool {
    transcript
        .message(node)
        .is_some_and(|message| message.place == Place::Instructions)
}

struct Writer<'a> {
    losses: &'a mut Losses,
    system: Vec<Node>,
    messages: Vec<Value>,
    /// The message that takes further blocks, and its role.
    open: Option<(&'static str, Vec<Value>)>,
    /// Instructions that wait for the next user message.
    reminders: Vec<Value>,
}

impl Writer<'_> {
    fn push_native(&mut self, message: Message, nodes: Vec<Node>) -> Result<(), Unsupported> {
        if message.place == Place::Instructions {
            self.system.extend(nodes);
            return Ok(());
        }
        self.close();
        self.flush_reminders();
        let Message {
            id,
            place: _,
            phase: _,
            until_next_user,
            cache: _,
            native,
        } = message;
        let layout = native
            .and_then(|native| native.into_layout(ORIGIN))
            .unwrap_or_default();
        let role = match nodes.first().map(|node| &node.role) {
            Some(Role::Tool) | None => "user".to_owned(),
            Some(role) => role.as_str().to_owned(),
        };
        let mut effort = None;
        let mut parts = Vec::with_capacity(nodes.len());
        let empty = matches!(nodes.as_slice(), [node] if node.kind == Kind::Empty);
        for node in nodes {
            match node.kind {
                Kind::ConfigUpdate(update) if update.tools.is_none() => {
                    effort = update.reasoning.and_then(|reasoning| reasoning.effort);
                }
                _ => parts.push(node),
            }
        }
        let mut object = Map::new();
        object.put("role", role);
        let written = content(
            parts,
            layout.spelling("content"),
            Side::Provider,
            self.losses,
        )?;
        if written.is_none() && effort.is_none() && !empty {
            return Ok(());
        }
        object.put_some("content", written);
        if until_next_user {
            object.put("clear_at", "next_user_message");
        }
        object.put_some("output_config", effort.as_ref().map(effort_config));
        object.put_some("id", id);
        self.messages.push(Value::Object(layout.fill(object)));
        Ok(())
    }

    fn push(&mut self, node: Node) -> Result<(), Unsupported> {
        let result = matches!(node.kind, Kind::ToolResult(_));
        let role = match &node.role {
            Role::Assistant => "assistant",
            Role::User | Role::Tool => "user",
            Role::System | Role::Developer => return self.push_instruction(node),
            Role::Other(_) => return Err(unsupported("a message with an unknown role")),
        };
        // Context that a client labels as tool output has no call to answer.
        if let Kind::ToolResult(uncalled) = node.kind {
            if uncalled.call_id.is_none() {
                for mut part in uncalled.output {
                    part.role = Role::User;
                    self.push(part)?;
                }
                return Ok(());
            }
            let node = Node {
                kind: Kind::ToolResult(uncalled),
                ..node
            };
            return self.push_block(role, result, node);
        }
        self.push_block(role, result, node)
    }

    fn push_block(
        &mut self,
        role: &'static str,
        result: bool,
        node: Node,
    ) -> Result<(), Unsupported> {
        let Some(value) = block(node, Side::Provider, self.losses)? else {
            return Ok(());
        };
        let continues = self.open.as_ref().is_some_and(|(open, blocks)| {
            *open == role && (!result || blocks.iter().all(is_tool_result))
        });
        if !continues {
            self.close();
            if role != "user" {
                self.flush_reminders();
            }
        }
        let (_, blocks) = self.open.get_or_insert_with(|| (role, Vec::new()));
        blocks.push(value);
        Ok(())
    }

    fn push_instruction(&mut self, node: Node) -> Result<(), Unsupported> {
        if self.messages.is_empty() && self.open.is_none() {
            self.system.push(node);
            return Ok(());
        }
        self.close();
        self.reminders
            .extend(block(node, Side::Provider, self.losses)?);
        Ok(())
    }

    fn close(&mut self) {
        let Some((role, mut blocks)) = self.open.take() else {
            return;
        };
        if role == "user" && !self.reminders.is_empty() {
            let after_results = blocks
                .iter()
                .take_while(|value| is_tool_result(value))
                .count();
            let reminders = self.reminders.drain(..).map(reminder);
            blocks.splice(after_results..after_results, reminders);
        }
        self.messages.push(message(role, blocks));
    }

    /// Without a user message to carry them, the instructions form a message of their own.
    fn flush_reminders(&mut self) {
        if !self.reminders.is_empty() {
            let blocks = std::mem::take(&mut self.reminders);
            self.messages.push(message("system", blocks));
        }
    }

    fn finish(mut self, system: Option<&Spelling>) -> Result<Conversation, Unsupported> {
        self.close();
        self.flush_reminders();
        let instructions = std::mem::take(&mut self.system);
        Ok(Conversation {
            system: content(instructions, system, Side::Provider, self.losses)?,
            messages: self.messages,
        })
    }
}

fn effort_config(effort: &Effort) -> Object {
    let mut config = Map::new();
    config.put("effort", effort.as_str());
    config
}

fn message(role: &str, blocks: Vec<Value>) -> Value {
    let mut object = Map::new();
    object.put("role", role);
    object.put("content", blocks);
    Value::Object(object)
}

fn is_tool_result(block: &Value) -> bool {
    block.get("type").is_some_and(|kind| kind == "tool_result")
}

fn reminder(mut block: Value) -> Value {
    if let Some(Value::String(text)) = block.get_mut("text") {
        *text = format!("<system-reminder>\n{text}\n</system-reminder>");
    }
    block
}
