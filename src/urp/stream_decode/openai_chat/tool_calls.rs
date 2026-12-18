//! Chat tool calls: `delta.tool_calls[]` fragments, tool-call content blocks, the deprecated
//! `function_call`, and their terminal `message` snapshots (PC7, PC7f).

use super::super::EventTx;
use super::reasoning::snapshot_suffix;
use super::state::ChatStreamState;
use crate::error::{AppError, AppResult};
use crate::urp::capabilities::{ChatWirePath, merge_chat_json};
use crate::urp::decode::{parse_tool_call_arguments_value, tool_call_extra};
use crate::urp::{
    CHAT_CALL_CHUNK_EXTRA_KEY, CHAT_LEGACY_FUNCTION_CALL_EXTRA_KEY, Node, NodeDelta, NodeHeader,
    ToolCallType, UrpStreamEvent, is_internal_key, synthetic_tool_call_id,
};
use reqwest::StatusCode;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::collections::hash_map::Entry;

#[derive(Clone, Default)]
struct ToolCallState {
    /// Unset until the call has a name, because its header carries the name.
    node_index: Option<u32>,
    /// `NodeDone` went out before the terminal frame.
    done: bool,
    item_id: String,
    call_id: Option<String>,
    tool_type: ToolCallType,
    name: String,
    arguments: String,
    wire: CallWireMetadata,
    /// Decoded from the deprecated `function_call` member.
    legacy: bool,
    wire_index: Option<u64>,
}

impl ToolCallState {
    fn into_node(self) -> Node {
        let mut extra_body = self.wire.extra_body;
        if self.legacy {
            extra_body.insert(
                CHAT_LEGACY_FUNCTION_CALL_EXTRA_KEY.to_owned(),
                Value::Bool(true),
            );
        }
        Node::ToolCall {
            namespace: None,
            signature: self.wire.signature,
            call_id: self.call_id.unwrap_or_else(|| self.item_id.clone()),
            id: Some(self.item_id),
            tool_type: self.tool_type,
            name: self.name,
            arguments: self.arguments,
            cache_breakpoint: None,
            extra_body,
        }
    }
}

/// Tool calls in first-seen order. Chat upstreams can interleave the arguments of parallel
/// calls, so a call completes before the terminal frame only once the stream moved past it
/// with complete JSON arguments (PC7h).
#[derive(Default)]
pub(super) struct ToolCalls {
    calls: Vec<ToolCallState>,
    /// Native `index` to position in `calls`.
    by_wire_index: HashMap<u64, usize>,
    /// The call announced last; the next node start may complete it.
    pub(super) last_announced: Option<usize>,
}

#[derive(Clone, Default)]
struct CallWireMetadata {
    signature: Option<Value>,
    extra_body: HashMap<String, Value>,
}

impl CallWireMetadata {
    fn update(&mut self, fragment: &Map<String, Value>, path: &ChatWirePath) {
        if self.signature.is_none() {
            self.signature = path
                .read_nonempty_str(fragment)
                .map(|sig| Value::String(sig.to_owned()));
        }
        for (key, value) in tool_call_extra(fragment, path).filter(|(key, _)| key != "index") {
            match self.extra_body.entry(key) {
                Entry::Occupied(mut entry) => merge_chat_json(entry.get_mut(), value),
                Entry::Vacant(entry) => {
                    entry.insert(value);
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum CallSurface {
    ToolCalls,
    Content,
    Legacy,
}

impl ToolCalls {
    /// The call a fragment continues: the call of its id, else the call bound to its native
    /// `index`, else the call at its index or list position that no other index, id, or name
    /// claims. A delta list starts with the latest call; a snapshot lists every call.
    fn resolve(
        &self,
        id: Option<&str>,
        name: Option<&str>,
        index: Option<u64>,
        list_position: usize,
        snapshot: bool,
    ) -> Option<usize> {
        if let Some(id) = id
            && let Some(position) = self
                .calls
                .iter()
                .position(|call| call.call_id.as_deref() == Some(id))
        {
            return Some(position);
        }
        let accepts_id = |call: &ToolCallState| id.is_none() || call.call_id.is_none();
        if let Some(&position) = index.and_then(|index| self.by_wire_index.get(&index)) {
            return accepts_id(&self.calls[position]).then_some(position);
        }
        let unbound = |position: &usize| {
            self.calls.get(*position).is_some_and(|call| {
                accepts_id(call)
                    && (index.is_none() || call.wire_index.is_none())
                    && (call.name.is_empty() || name.is_none_or(|name| call.name == name))
            })
        };
        let listed = if snapshot || list_position > 0 {
            Some(list_position)
        } else {
            self.calls.len().checked_sub(1)
        };
        [index.and_then(|index| usize::try_from(index).ok()), listed]
            .into_iter()
            .flatten()
            .find(unbound)
    }

    /// Every announced call with whether its `NodeDone` already went out.
    pub(super) fn into_nodes(self) -> impl Iterator<Item = (u32, Node, bool)> {
        self.calls.into_iter().filter_map(|call| {
            let node_index = call.node_index?;
            let done = call.done;
            Some((node_index, call.into_node(), done))
        })
    }
}

impl ChatStreamState {
    /// Only parallel lists need staging. Count emitted fragments, not source entries:
    /// a nameless call can be held back, and NodeDone can intervene between fragments.
    pub(super) async fn on_tool_call_list(&mut self, calls: &[Value]) -> AppResult<()> {
        match calls {
            [] => return Ok(()),
            [call] => {
                return self
                    .on_tool_call_delta(call, 0, CallSurface::ToolCalls)
                    .await;
            }
            _ => {}
        }
        let tx = std::mem::replace(&mut self.tx, EventTx::local());
        let result: AppResult<()> = async {
            for (position, call) in calls.iter().enumerate() {
                self.on_tool_call_delta(call, position, CallSurface::ToolCalls)
                    .await?;
            }
            Ok(())
        }
        .await;
        let EventTx::Local(mut events) = std::mem::replace(&mut self.tx, tx) else {
            unreachable!()
        };
        result?;
        let mut more = false;
        for event in events.iter_mut().rev() {
            let extra = match event {
                UrpStreamEvent::NodeStart {
                    header: NodeHeader::ToolCall { .. },
                    extra_body,
                    ..
                }
                | UrpStreamEvent::NodeDelta {
                    delta: NodeDelta::ToolCallArguments { .. },
                    extra_body,
                    ..
                } => extra_body,
                _ => continue,
            };
            if more {
                // true joins a header to its arguments; false joins parallel list entries.
                extra
                    .entry(CHAT_CALL_CHUNK_EXTRA_KEY.into())
                    .or_insert(Value::Bool(false));
            }
            more = true;
        }
        for event in events {
            self.send(event).await?;
        }
        Ok(())
    }

    pub(super) async fn on_tool_call_delta(
        &mut self,
        raw: &Value,
        list_position: usize,
        surface: CallSurface,
    ) -> AppResult<()> {
        self.apply_tool_call(raw, list_position, surface, false)
            .await
    }

    /// PC7f: a snapshot call completes its streamed call with the argument suffix the stream
    /// lacked; a call the stream never announced streams in full.
    pub(super) async fn on_terminal_tool_call(
        &mut self,
        raw: &Value,
        list_position: usize,
        surface: CallSurface,
    ) -> AppResult<()> {
        self.apply_tool_call(raw, list_position, surface, true)
            .await
    }

    /// Merges a fragment into its call and streams its arguments. A call without a name
    /// buffers them until its name arrives.
    async fn apply_tool_call(
        &mut self,
        raw: &Value,
        list_position: usize,
        surface: CallSurface,
        snapshot: bool,
    ) -> AppResult<()> {
        let Some(fragment) = raw.as_object() else {
            return Ok(());
        };
        let id = fragment_call_id(fragment);
        let name = fragment_name(fragment);
        let index = fragment.get("index").and_then(Value::as_u64);
        let arguments = arguments_text(fragment).map_err(|error| {
            AppError::new(
                StatusCode::BAD_GATEWAY,
                "payload_spool_failed",
                error.to_string(),
            )
        })?;
        let position = match self
            .tool_calls
            .resolve(id, name, index, list_position, snapshot)
        {
            Some(position) => position,
            None if id.is_none() && index.is_none() && name.is_none() && arguments.is_empty() => {
                return Ok(());
            }
            None => {
                self.tool_calls.calls.push(ToolCallState {
                    item_id: synthetic_tool_call_id(),
                    ..Default::default()
                });
                self.tool_calls.calls.len() - 1
            }
        };
        let call = &mut self.tool_calls.calls[position];
        // Only whitespace can follow the complete arguments of a completed call.
        if call.done {
            return Ok(());
        }
        if let Some(index) = index {
            call.wire_index = Some(index);
            self.tool_calls.by_wire_index.insert(index, position);
        }
        if let Some(path) = self
            .wire_paths
            .as_ref()
            .and_then(|paths| paths.tool_signature.as_ref())
            .filter(|_| matches!(surface, CallSurface::ToolCalls))
        {
            call.wire.update(fragment, path);
        }
        // The header fixed the call id; a later id cannot change the announced call.
        if call.call_id.is_none() && call.node_index.is_none() {
            call.call_id = id.map(str::to_owned);
        }
        if call.name.is_empty()
            && let Some(name) = name
        {
            call.name = name.to_owned();
        }
        if tool_call_type(fragment) == ToolCallType::Custom {
            call.tool_type = ToolCallType::Custom;
        }
        call.legacy |= matches!(surface, CallSurface::Legacy);
        let arguments = if snapshot {
            snapshot_suffix(&call.arguments, &arguments)
                .unwrap_or_default()
                .to_owned()
        } else {
            arguments
        };
        call.arguments.push_str(&arguments);
        let Some(node_index) = call.node_index else {
            if !call.name.is_empty() {
                return self.announce_call(position).await;
            }
            if let Some(previous) = self.tool_calls.last_announced.take() {
                self.close_completed_call(previous).await?;
            }
            return Ok(());
        };
        if !arguments.is_empty() {
            let extra_body = self.take_delta_extra();
            self.send_delta(
                node_index,
                NodeDelta::ToolCallArguments { arguments },
                extra_body,
            )
            .await?;
        }
        if Some(node_index) != self.latest_node_index() {
            self.close_completed_call(position).await?;
        }
        Ok(())
    }

    /// Starts the node of a call with the arguments it buffered.
    async fn announce_call(&mut self, position: usize) -> AppResult<()> {
        let mut extra_body = self.take_delta_extra();
        let call = &self.tool_calls.calls[position];
        if !call.arguments.is_empty() {
            extra_body.insert(CHAT_CALL_CHUNK_EXTRA_KEY.into(), Value::Bool(true));
        }
        if call.legacy {
            extra_body.insert(
                CHAT_LEGACY_FUNCTION_CALL_EXTRA_KEY.to_owned(),
                Value::Bool(true),
            );
        }
        let header = NodeHeader::ToolCall {
            namespace: None,
            signature: call.wire.signature.clone(),
            id: None,
            tool_type: call.tool_type,
            call_id: call.call_id.as_ref().unwrap_or(&call.item_id).clone(),
            name: call.name.clone(),
        };
        let node_index = self.start_node(header, extra_body).await?;
        self.tool_calls.last_announced = Some(position);
        let call = &mut self.tool_calls.calls[position];
        call.node_index = Some(node_index);
        if !call.arguments.is_empty() {
            let delta = NodeDelta::ToolCallArguments {
                arguments: call.arguments.clone(),
            };
            self.send_delta(node_index, delta, HashMap::new()).await?;
        }
        Ok(())
    }

    /// Announces the calls whose name never arrived. A call with neither an id nor arguments
    /// only ever carried metadata, such as a signature frame without its call.
    pub(super) async fn flush_pending_calls(&mut self) -> AppResult<()> {
        for position in 0..self.tool_calls.calls.len() {
            let call = &self.tool_calls.calls[position];
            if call.node_index.is_none() && (call.call_id.is_some() || !call.arguments.is_empty()) {
                self.announce_call(position).await?;
            }
        }
        Ok(())
    }

    /// Completes an announced function call whose arguments form a JSON object, which only
    /// whitespace can extend. Free-form input and partial JSON can still grow in an
    /// interleaved fragment, and a configured signature can trail the arguments.
    pub(super) async fn close_completed_call(&mut self, position: usize) -> AppResult<()> {
        let awaits_signature = self
            .wire_paths
            .as_ref()
            .is_some_and(|paths| paths.tool_signature.is_some());
        let call = &mut self.tool_calls.calls[position];
        let arguments = call.arguments.trim_ascii();
        if call.done
            || call.tool_type != ToolCallType::Function
            || (awaits_signature && !call.legacy && call.wire.signature.is_none())
            || !complete_function_arguments(arguments)
        {
            return Ok(());
        }
        let node_index = call.node_index.expect("announced call");
        call.done = true;
        let node = call.clone().into_node();
        self.send_done(node_index, node).await
    }
}

fn complete_function_arguments(arguments: &str) -> bool {
    if crate::payload::has_large_text(arguments) {
        return crate::urp::tool_call_json::parse_tool_call_json(arguments)
            .is_ok_and(|value| value.is_object());
    }
    arguments.starts_with('{')
        && arguments.ends_with('}')
        && serde_json::from_str::<serde::de::IgnoredAny>(arguments).is_ok()
}

/// The deprecated `function_call` member as a `tool_calls[]` entry with `index = 0` and the
/// legacy call id of its name.
pub(super) fn legacy_function_call_as_tool_call(function_call: &Value) -> Option<Value> {
    let mut function = function_call.as_object()?.clone();
    function.retain(|key, _| !is_internal_key(key));
    if function.is_empty() {
        return None;
    }
    let name = function
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .map(str::to_string);
    let mut normalized = Map::from_iter([
        ("index".to_string(), Value::from(0)),
        ("type".to_string(), Value::String("function".to_string())),
        ("function".to_string(), Value::Object(function)),
    ]);
    if let Some(name) = name {
        normalized.insert(
            "id".to_string(),
            Value::String(format!("legacy_function:{name}")),
        );
    }
    Some(Value::Object(normalized))
}

fn fragment_call_id(fragment: &Map<String, Value>) -> Option<&str> {
    [fragment.get("id"), fragment.get("call_id")]
        .into_iter()
        .flatten()
        .find_map(|value| value.as_str().filter(|id| !id.is_empty()))
}

fn fragment_name(fragment: &Map<String, Value>) -> Option<&str> {
    [
        fragment.get("name"),
        fragment.get("function").and_then(|body| body.get("name")),
        fragment.get("custom").and_then(|body| body.get("name")),
    ]
    .into_iter()
    .flatten()
    .find_map(|value| value.as_str().filter(|name| !name.is_empty()))
}

/// The argument text of a fragment. An empty `tool_use` input object carries no arguments.
fn arguments_text(fragment: &Map<String, Value>) -> std::io::Result<String> {
    let Some(value) = parse_tool_call_arguments_value(fragment) else {
        return Ok(String::new());
    };
    if fragment.get("type").and_then(Value::as_str) == Some("tool_use")
        && value.as_object().is_some_and(Map::is_empty)
    {
        return Ok(String::new());
    }
    crate::urp::tool_call_json::argument_text(&value)
}

fn tool_call_type(fragment: &Map<String, Value>) -> ToolCallType {
    if matches!(
        fragment.get("type").and_then(Value::as_str),
        Some("custom" | "custom_tool_call")
    ) || fragment.contains_key("custom")
    {
        ToolCallType::Custom
    } else {
        ToolCallType::Function
    }
}
