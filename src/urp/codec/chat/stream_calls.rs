//! Tool calls in the pieces of a stream.
//!
//! Vendors repeat the name or the id in every piece, leave the index out, or give the same index to
//! every call. A piece therefore belongs to the call of its id, or else to that of its index, or
//! else to the latest one.

use super::{calls, google_signature};
use crate::urp::{
    Delta, Kind, MessageId, Reader, Sealed, Slot, ToolSyntax,
    codec::stream::{Assembly, take_deltas},
    codec::value::{filled, token},
};
use serde_json::Value;

#[derive(Debug, Default)]
pub(super) struct Calls {
    calls: Vec<Call>,
    /// The call in `function_call`.
    function_call: Option<u32>,
}

#[derive(Debug, Default)]
struct Call {
    /// Absent until the call has a name.
    node: Option<u32>,
    index: Option<u64>,
    id: Option<String>,
    /// What came before the name.
    pending: String,
}

/// What a piece says.
struct Piece {
    index: Option<u64>,
    id: Option<String>,
    name: Option<String>,
    syntax: ToolSyntax,
    arguments: Option<String>,
    signature: Option<Sealed>,
}

impl Calls {
    /// Reads `tool_calls` and `function_call` of one delta. New nodes go to `started`.
    pub fn read(
        &mut self,
        delta: &mut Reader,
        message: MessageId,
        assembly: &mut Assembly,
        started: &mut Vec<u32>,
    ) {
        let mut at = 0;
        let _ = delta.list(calls::CALLS, |value| {
            let slot = self.read_piece(value, at, message, assembly, started)?;
            at += 1;
            Ok(((), slot))
        });
        self.read_function_call(delta, message, assembly, started);
    }

    /// Whether the delta holds a piece of a call.
    pub fn is_in(delta: &Reader) -> bool {
        let calls = delta.peek(calls::CALLS).and_then(Value::as_array);
        calls.is_some_and(|calls| !calls.is_empty())
            || delta.peek("function_call").is_some_and(Value::is_object)
    }

    /// Whether a call never got its name, so that nobody can run it.
    pub fn is_broken(&self) -> bool {
        self.calls
            .iter()
            .any(|call| call.node.is_none() && (call.id.is_some() || !call.pending.is_empty()))
    }

    fn read_piece(
        &mut self,
        value: Value,
        at: usize,
        message: MessageId,
        assembly: &mut Assembly,
        started: &mut Vec<u32>,
    ) -> Result<Slot, Value> {
        let syntax = calls::syntax_of(&value);
        let Value::Object(object) = value else {
            return Err(value);
        };
        let mut reader = Reader::new(object);
        let member = calls::members(syntax).0;
        let text = |value: Option<&Value>| {
            let text = value.and_then(Value::as_str);
            text.filter(|text| !text.is_empty()).map(str::to_owned)
        };
        let id = text(reader.peek("id"));
        let index = reader.peek("index").and_then(Value::as_u64);
        let name = text(reader.peek(member).and_then(|inner| inner.get("name")));
        let known = self.find(id.as_deref(), index, at);
        let is_new = known.is_none_or(|at| self.calls[at].node.is_none());
        if is_new {
            // The first piece owns these. Later ones only repeat them.
            let _ = reader.take("id", filled);
            let _ = reader.take_spelled("type", token);
        }
        let arguments = reader.object(member, |inner| {
            if is_new {
                let _ = inner.take("name", filled);
            }
            calls::read_arguments(inner, syntax)
        });
        let piece = Piece {
            index,
            id,
            name,
            syntax,
            arguments: arguments.flatten(),
            signature: google_signature(&mut reader),
        };
        let at = known.unwrap_or_else(|| {
            self.calls.push(Call::default());
            self.calls.len() - 1
        });
        let node = self.apply(at, piece, message, assembly);
        if is_new {
            started.extend(node);
        }
        Ok(match node {
            Some(_) => Slot::Object(reader.finish()),
            // The client gets the call when its name is known.
            None => Slot::Removed,
        })
    }

    fn find(&self, id: Option<&str>, index: Option<u64>, at: usize) -> Option<usize> {
        let same_id = |call: &Call| id.is_some() && call.id.as_deref() == id;
        if let Some(found) = self.calls.iter().position(same_id) {
            return Some(found);
        }
        let same_index = |call: &Call| index.is_some() && call.index == index;
        let found = match self.calls.iter().rposition(same_index) {
            Some(found) => found,
            None if index.is_some() => return None,
            None if at > 0 => at,
            None => self.calls.len().checked_sub(1)?,
        };
        // A new id under a known index is another call.
        let free = id.is_none() || self.calls.get(found)?.id.is_none();
        free.then_some(found)
    }

    /// Returns the node of the call, once it has one.
    fn apply(
        &mut self,
        at: usize,
        piece: Piece,
        message: MessageId,
        assembly: &mut Assembly,
    ) -> Option<u32> {
        let Piece {
            index,
            id,
            name,
            syntax,
            arguments,
            signature,
        } = piece;
        self.close_complete(at, assembly);
        let call = &mut self.calls[at];
        call.index = index.or(call.index);
        if call.id.is_none() {
            call.id = id;
        }
        let node = match (call.node, name) {
            (Some(node), _) => node,
            (None, Some(name)) => {
                let mut node = calls::node(call.id.clone(), name, syntax, None);
                node.msg = Some(message);
                node.signature = signature.clone();
                let node = assembly.open(node);
                call.node = Some(node);
                if !call.pending.is_empty() {
                    let text = std::mem::take(&mut call.pending);
                    assembly.delta(node, Delta::Arguments { text });
                }
                node
            }
            (None, None) => {
                call.pending.push_str(&arguments.unwrap_or_default());
                return None;
            }
        };
        if let Some(text) = arguments {
            assembly.delta(node, Delta::Arguments { text });
        }
        if let Some(signature) =
            signature.filter(|held| assembly.node(node).signature.as_ref() != Some(held))
        {
            assembly.delta(node, Delta::Signature { signature });
        }
        self.close_complete(self.calls.len() - 1, assembly);
        Some(node)
    }

    /// Ends every call but the one at `open` whose arguments are complete. Clients of some protocols
    /// can only see one call at a time.
    fn close_complete(&self, open: usize, assembly: &mut Assembly) {
        let others = self.calls.iter().enumerate().filter(|(at, _)| *at != open);
        for node in others.filter_map(|(_, call)| call.node) {
            if !assembly.is_open(node) {
                continue;
            }
            if let Kind::ToolCall(call) = &assembly.node(node).kind
                && call.syntax == ToolSyntax::Function
                && is_complete(call.arguments.as_deref().unwrap_or_default())
            {
                assembly.close(node, None);
            }
        }
    }

    fn read_function_call(
        &mut self,
        delta: &mut Reader,
        message: MessageId,
        assembly: &mut Assembly,
        started: &mut Vec<u32>,
    ) {
        if let Some(node) = self.function_call {
            let text = delta.object("function_call", |call| {
                calls::read_arguments(call, ToolSyntax::Function)
            });
            if let Some(text) = text.flatten() {
                assembly.delta(node, Delta::Arguments { text });
            }
            return;
        }
        let Some(mut node) = calls::read_function_call(delta) else {
            return;
        };
        node.msg = Some(message);
        let deltas = take_deltas(&mut node);
        let index = assembly.open(node);
        for delta in deltas {
            assembly.delta(index, delta);
        }
        self.function_call = Some(index);
        started.push(index);
    }
}

/// Whether only white space can follow, because the text is a JSON object.
fn is_complete(arguments: &str) -> bool {
    let arguments = arguments.trim_ascii();
    arguments.starts_with('{')
        && arguments.ends_with('}')
        && serde_json::from_str::<serde::de::IgnoredAny>(arguments).is_ok()
}
