//! Images inside the JSON arguments of a function call, such as a screenshot for another tool.

use super::Compressor;
use crate::media::bytes::parse_data_url;
use crate::payload;
use crate::urp::{
    Delta, EventKind, Kind, Node, Shared, StreamEvent, ToolCall, ToolSyntax,
    tool_call_json::{parse_tool_call_json, serialize_tool_call_json},
};
use serde_json::Value;
use std::collections::HashMap;

/// Arguments that can hold an image, and their JSON.
pub(in crate::media) struct Arguments<'a> {
    text: &'a mut String,
    json: Value,
}

/// The arguments of every function call.
pub(in crate::media) fn in_nodes(nodes: &mut [Shared<Node>]) -> Vec<Arguments<'_>> {
    let is_candidate = |node: &Node| match &node.kind {
        Kind::ToolCall(call) => call.arguments.as_deref().is_some_and(can_hold_image),
        _ => false,
    };
    nodes
        .iter_mut()
        .filter(|node| is_candidate(node))
        .filter_map(|node| read(function_arguments(node)?))
        .collect()
}

fn function_arguments(node: &mut Node) -> Option<&mut String> {
    match &mut node.kind {
        Kind::ToolCall(ToolCall {
            syntax: ToolSyntax::Function,
            arguments,
            ..
        }) => arguments.as_mut(),
        _ => None,
    }
}

fn can_hold_image(text: &str) -> bool {
    ["base64", "image"].iter().all(|word| text.contains(word)) || payload::has_large_text(text)
}

/// `None` when the text is not complete, or no image can be in it.
fn read(text: &mut String) -> Option<Arguments<'_>> {
    if !can_hold_image(text) {
        return None;
    }
    let json = parse_tool_call_json(text).ok()?;
    Some(Arguments { text, json })
}

/// What the client has of the arguments of a call that is still open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sent {
    Nothing,
    /// All of them at once, which leaves room to change them.
    Whole,
    /// A part. The complete arguments have to repeat it, so they stay as they are.
    Pieces,
}

/// The function calls of a stream.
#[derive(Debug, Default)]
pub(in crate::media) struct Calls(HashMap<u32, Sent>);

impl Calls {
    /// The arguments that can still change.
    pub(in crate::media) fn in_events<'a>(
        &mut self,
        events: &'a mut [StreamEvent],
    ) -> Vec<Arguments<'a>> {
        let mut found = Vec::new();
        for event in events {
            match &mut event.kind {
                EventKind::NodeStart { index, node } => {
                    if let Kind::ToolCall(ToolCall {
                        syntax: ToolSyntax::Function,
                        ..
                    }) = node.kind
                    {
                        self.0.insert(*index, Sent::Nothing);
                    }
                    let start = function_arguments(node);
                    found.extend(start.and_then(|text| self.piece(*index, text)));
                }
                EventKind::NodeDelta {
                    index,
                    delta: Delta::Arguments { text },
                } => found.extend(self.piece(*index, text)),
                EventKind::NodeDone { index, node } => {
                    found.extend(self.complete(Some(*index), node));
                }
                EventKind::Done { output, .. } => {
                    for entry in output {
                        found.extend(self.complete(entry.index, &mut entry.node));
                    }
                }
                _ => {}
            }
        }
        found
    }

    fn piece<'a>(&mut self, index: u32, text: &'a mut String) -> Option<Arguments<'a>> {
        let sent = self.0.get_mut(&index)?;
        if *sent != Sent::Nothing || text.is_empty() {
            return None;
        }
        let whole = read(text);
        *sent = match whole {
            Some(_) => Sent::Whole,
            None => Sent::Pieces,
        };
        whole
    }

    fn complete<'a>(&self, index: Option<u32>, node: &'a mut Node) -> Option<Arguments<'a>> {
        let sent = index.and_then(|index| self.0.get(&index));
        if sent == Some(&Sent::Pieces) {
            return None;
        }
        read(function_arguments(node)?)
    }
}

impl Compressor<'_> {
    pub(in crate::media) async fn arguments(
        &mut self,
        found: Vec<Arguments<'_>>,
    ) -> Result<(), String> {
        for Arguments { text, mut json } in found {
            if self.in_json(&mut json).await? {
                *text = serialize_tool_call_json(&json)
                    .map_err(|error| format!("serialize image tool arguments: {error}"))?;
            }
        }
        Ok(())
    }

    /// Returns whether an image changed.
    async fn in_json(&mut self, json: &mut Value) -> Result<bool, String> {
        let mut changed = false;
        let mut pending = vec![json];
        while let Some(value) = pending.pop() {
            match value {
                Value::String(url) => {
                    let Some((media_type, data)) = parse_data_url(url) else {
                        continue;
                    };
                    if let Some(image) = self.image(media_type, data).await? {
                        *url = format!("data:{};base64,{}", image.media_type, image.data_base64);
                        changed = true;
                    }
                }
                Value::Array(items) => pending.extend(items),
                Value::Object(object) => {
                    changed |= self.in_block(object).await?;
                    pending.extend(object.values_mut());
                }
                _ => {}
            }
        }
        Ok(changed)
    }

    /// Compresses an image block as Messages writes it.
    async fn in_block(
        &mut self,
        object: &mut serde_json::Map<String, Value>,
    ) -> Result<bool, String> {
        const IMAGES: [&str; 4] = ["image", "input_image", "output_image", "image_url"];
        let kind = object.get("type").and_then(Value::as_str);
        if !kind.is_some_and(|kind| IMAGES.contains(&kind)) {
            return Ok(false);
        }
        let Some(Value::Object(source)) = object.get_mut("source") else {
            return Ok(false);
        };
        let text = |key: &str| source.get(key).and_then(Value::as_str);
        let (Some("base64"), Some(media_type), Some(data)) =
            (text("type"), text("media_type"), text("data"))
        else {
            return Ok(false);
        };
        let Some(image) = self.image(media_type, data).await? else {
            return Ok(false);
        };
        source.insert("media_type".into(), image.media_type.into());
        source.insert("data".into(), image.data_base64.into());
        Ok(true)
    }
}
