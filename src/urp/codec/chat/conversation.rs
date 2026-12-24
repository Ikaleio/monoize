//! Reads and writes the `messages` of a request.
//!
//! A message of this protocol goes back as it came. The nodes of any other one follow the rules of
//! this protocol: an answer and its calls share a message, a tool result and an instruction have one
//! of their own.

use super::write::message;
use super::{Form, ORIGIN, marker, message as members, unsupported};
use crate::urp::{
    ChatDialect, Kind, Losses, Message, MessageId, Native, Node, Owner, Phase, Reader, Role,
    ToolResult, ToolStatus, ToolSyntax, Transcript, Unsupported,
    codec::Malformed,
    codec::adapt::is_native,
    codec::value::{Object, Put, filled, token},
};
use serde_json::{Map, Value};
use std::collections::HashSet;

pub(super) fn read(reader: &mut Reader) -> Result<Transcript, Malformed> {
    let messages = reader.take("messages", |value| match value {
        Value::Array(messages) => Ok(messages),
        other => Err(other),
    });
    let mut transcript = Transcript::default();
    for value in messages.ok_or_else(|| Malformed::new("missing messages"))? {
        let Value::Object(object) = value else {
            return Err(Malformed::new("messages: each message must be an object"));
        };
        read_message(object, &mut transcript)?;
    }
    mark_custom_results(&mut transcript.nodes);
    Ok(transcript)
}

/// A result does not say that it answers a custom call, but the call before it does.
fn mark_custom_results(nodes: &mut [Node]) {
    let mut custom = HashSet::new();
    for node in nodes {
        match &mut node.kind {
            Kind::ToolCall(call) if call.syntax == ToolSyntax::Custom => {
                custom.extend(call.call_id.clone());
            }
            Kind::ToolResult(result)
                if result
                    .call_id
                    .as_ref()
                    .is_some_and(|id| custom.contains(id)) =>
            {
                result.syntax = ToolSyntax::Custom;
            }
            _ => {}
        }
    }
}

fn read_message(object: Object, transcript: &mut Transcript) -> Result<(), Malformed> {
    let mut reader = Reader::new(object);
    let role = members::role(&reader)
        .ok_or_else(|| Malformed::new("messages: each message requires a string role"))?;
    let _ = reader.take_spelled("role", token);
    let nodes = match role {
        Role::Tool => vec![read_result(&mut reader)],
        _ => members::read(&mut reader, &role),
    };
    let cache = marker(&mut reader);
    let id = transcript.open(Message {
        id: reader.take("id", filled),
        phase: reader.take("phase", filled).map(Phase::from),
        cache,
        native: Some(Native::new(ORIGIN, reader.finish())),
        ..Message::default()
    });
    transcript.nodes.extend(nodes.into_iter().map(|mut node| {
        node.msg = Some(id);
        node
    }));
    transcript.close(id, role);
    Ok(())
}

fn read_result(reader: &mut Reader) -> Node {
    let result = ToolResult {
        call_id: reader.take("tool_call_id", filled),
        name: reader.take("name", filled),
        namespace: None,
        syntax: ToolSyntax::Function,
        is_error: false,
        status: None,
        caller: None,
        output: members::read_content(reader, &Role::Tool),
    };
    Node::new(Role::Tool, Kind::ToolResult(result))
}

pub(super) fn write(
    transcript: Transcript,
    form: &Form<'_>,
    losses: &mut Losses,
) -> Result<Vec<Value>, Unsupported> {
    let expired: Vec<bool> = (0..transcript.messages.len() as u32)
        .map(|id| transcript.is_expired(MessageId(id)))
        .collect();
    let mut writer = Writer {
        form,
        losses,
        messages: Vec::new(),
        open: None,
    };
    for (message, native, nodes) in into_runs(transcript) {
        if native {
            writer.push_native(message, nodes)?;
            continue;
        }
        if message.until_next_user && nodes.iter().any(|node| is_in(node, &expired)) {
            continue;
        }
        if message.phase.is_some() {
            writer.losses.add(Owner::Message, None, "phase");
        }
        for node in nodes {
            writer.push(node)?;
        }
    }
    writer.close()?;
    Ok(writer.messages)
}

fn is_in(node: &Node, expired: &[bool]) -> bool {
    node.msg
        .and_then(|id| expired.get(id.0 as usize))
        .is_some_and(|expired| *expired)
}

/// The messages with their nodes, and whether this protocol wrote them.
fn into_runs(transcript: Transcript) -> Vec<(Message, bool, Vec<Node>)> {
    let native: Vec<bool> = transcript
        .nodes
        .iter()
        .map(|node| is_native(&transcript, node, ORIGIN))
        .collect();
    let Transcript {
        mut messages,
        nodes,
    } = transcript;
    let mut runs: Vec<(Message, bool, Vec<Node>)> = Vec::new();
    let mut last = None;
    for (node, native) in nodes.into_iter().zip(native) {
        match runs.last_mut() {
            Some((_, _, run)) if last == Some(node.msg) => run.push(node),
            _ => {
                last = Some(node.msg);
                let message = node
                    .msg
                    .and_then(|id| messages.get_mut(id.0 as usize))
                    .map(std::mem::take);
                runs.push((message.unwrap_or_default(), native, vec![node]));
            }
        }
    }
    runs
}

struct Writer<'a, 'l> {
    form: &'a Form<'a>,
    losses: &'l mut Losses,
    messages: Vec<Value>,
    /// The message that takes further nodes of its role.
    open: Option<(Role, Vec<Node>)>,
}

impl Writer<'_, '_> {
    /// A transform may have turned a result into something else, or the other way round.
    fn push_native(&mut self, mut message: Message, nodes: Vec<Node>) -> Result<(), Unsupported> {
        self.close()?;
        let mut others: Vec<Node> = Vec::with_capacity(nodes.len());
        for node in nodes {
            match node.kind {
                Kind::ToolResult(result) => {
                    self.write_result(std::mem::take(&mut message), result, true)?;
                }
                _ => others.push(node),
            }
        }
        match others.first().map(|node| node.role.clone()) {
            Some(role) => self.write_message(message, role, others, Map::new()),
            None => Ok(()),
        }
    }

    fn push(&mut self, mut node: Node) -> Result<(), Unsupported> {
        if let Kind::ToolResult(result) = node.kind {
            if node.role == Role::Tool && result.call_id.is_some() {
                self.close()?;
                let message = Message {
                    cache: node.cache,
                    ..Message::default()
                };
                return self.write_result(message, result, false);
            }
            // Context that a client labels as tool output has no call to answer.
            for mut part in result.output {
                part.role = Role::User;
                self.push(part)?;
            }
            return Ok(());
        }
        let role = match &node.role {
            Role::Other(_) => return Err(unsupported("a message with an unknown role")),
            Role::Tool => Role::User,
            role => role.clone(),
        };
        let single = matches!(role, Role::System | Role::Developer);
        if single || !matches!(&self.open, Some((open, _)) if *open == role) {
            self.close()?;
        }
        // A marker at the end of a later message would widen the prefix.
        let marker = match self.form.dialect {
            ChatDialect::Vercel => node.cache.take(),
            _ => None,
        };
        let (_, nodes) = self.open.get_or_insert_with(|| (role, Vec::new()));
        nodes.push(node);
        if marker.is_some() {
            return self.close_with(Message {
                cache: marker,
                ..Message::default()
            });
        }
        Ok(())
    }

    fn close(&mut self) -> Result<(), Unsupported> {
        self.close_with(Message::default())
    }

    fn close_with(&mut self, message: Message) -> Result<(), Unsupported> {
        match self.open.take() {
            Some((role, nodes)) => self.write_message(message, role, nodes, Map::new()),
            None => Ok(()),
        }
    }

    fn write_message(
        &mut self,
        message: Message,
        role: Role,
        nodes: Vec<Node>,
        object: Object,
    ) -> Result<(), Unsupported> {
        let written = self::message(message, role, nodes, object, self.form, self.losses)?;
        self.messages
            .extend(written.map(|written| Value::Object(written.object)));
        Ok(())
    }

    fn write_result(
        &mut self,
        mut message: Message,
        result: ToolResult,
        native: bool,
    ) -> Result<(), Unsupported> {
        let ToolResult {
            call_id,
            name,
            namespace,
            syntax: _,
            is_error,
            status,
            caller: _,
            mut output,
        } = result;
        if namespace.is_some() {
            self.losses.add(Owner::Node, None, "namespace");
        }
        match status {
            // The model would take the part that is there for the whole result.
            Some(ToolStatus::Running) => return Err(unsupported("a tool that still runs")),
            Some(ToolStatus::Incomplete) => self.losses.add(Owner::Node, None, "status"),
            _ => {}
        }
        if is_error && !native {
            mark_failed(&mut output);
        }
        if !native
            && self.form.dialect != ChatDialect::Vercel
            && let Some(last) = output.last_mut()
        {
            last.cache = last.cache.take().or(message.cache.take());
        }
        let mut object = Map::new();
        object.put_some("tool_call_id", call_id);
        // Only the function messages of old clients need the name. The id says enough.
        object.put_some("name", name.filter(|_| native));
        self.write_message(message, Role::Tool, output, object)
    }
}

/// A tool message has no member for a failure, so its text says it.
fn mark_failed(output: &mut Vec<Node>) {
    match output.first_mut().map(|node| &mut node.kind) {
        Some(Kind::Text(text)) => text.text.insert_str(0, "Error: "),
        _ => output.insert(0, Node::text(Role::Tool, "Error")),
    }
}
