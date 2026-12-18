//! Node lifecycles: shape selection at `NodeStart`, deltas, and STR-15 completion.

use super::ChatStreamEncoder;
use super::media::{AudioProgress, is_message_audio};
use super::reasoning::{ReasoningFields, ReasoningProgress};
use super::text::TextProgress;
use super::wire::object;
use crate::error::AppResult;
use crate::urp::encode::openai_chat::encode_assistant_chat_message_from_nodes;
use crate::urp::stream_helpers::{
    chat_delta_path_custom_tool_input, chat_delta_path_function_call_arguments,
    chat_delta_path_tool_arguments,
};
use crate::urp::{
    AudioSource, CHAT_AUDIO_TAIL_EXTRA_KEY, CHAT_CALL_CHUNK_EXTRA_KEY, CHAT_DELTA_EXTRA_BODY_KEY,
    CHAT_LEGACY_FUNCTION_CALL_EXTRA_KEY, Node, NodeDelta, NodeHeader, ProviderProtocol,
    ToolCallType, integerize_tool_call_arguments_json, is_internal_key,
};
use serde_json::{Map, Value, json};
use std::borrow::Cow;
use std::collections::HashMap;

/// Cross-event state of one node.
#[derive(Default)]
pub(super) struct NodeState {
    pub(super) text: TextProgress,
    reasoning: ReasoningProgress,
    call: Option<CallShape>,
    /// The native opening frame also carried the next typed argument fragment.
    call_header: Option<Value>,
    /// Source prefix already emitted. Its wire spelling may be integerized.
    arguments: String,
    /// `NodeStart` selected the native `message.audio` shape.
    pub(super) message_audio: Option<Box<AudioProgress>>,
    pub(super) generated_image: bool,
    /// The whole-node fragment of a media, provider, or control node went out.
    emitted: bool,
}

/// The native shape of a call, fixed when its header goes out (CHAT-7a).
#[derive(Clone, Copy)]
enum CallShape {
    /// The deprecated assistant `function_call` member (PC2.9).
    LegacyFunction,
    Tool {
        index: usize,
        tool_type: ToolCallType,
    },
}

impl CallShape {
    fn header(self, call_id: &str, name: &str) -> Value {
        match self {
            Self::LegacyFunction => json!({ "function_call": { "name": name, "arguments": "" } }),
            Self::Tool {
                index,
                tool_type: ToolCallType::Function,
            } => json!({ "tool_calls": [{
                "index": index,
                "id": call_id,
                "type": "function",
                "function": { "name": name, "arguments": "" }
            }] }),
            Self::Tool {
                index,
                tool_type: ToolCallType::Custom,
            } => json!({ "tool_calls": [{
                "index": index,
                "id": call_id,
                "type": "custom",
                "custom": { "name": name, "input": "" }
            }] }),
        }
    }

    fn arguments(self, header: Option<Value>) -> (Value, fn(&mut Value, &str)) {
        match self {
            Self::LegacyFunction => (
                header.unwrap_or_else(|| json!({ "function_call": { "arguments": "" } })),
                chat_delta_path_function_call_arguments,
            ),
            Self::Tool {
                index,
                tool_type: ToolCallType::Function,
            } => (
                header.unwrap_or_else(|| {
                    json!({ "tool_calls": [{ "index": index, "function": { "arguments": "" } }] })
                }),
                chat_delta_path_tool_arguments,
            ),
            Self::Tool {
                index,
                tool_type: ToolCallType::Custom,
            } => (
                header.unwrap_or_else(|| {
                    json!({ "tool_calls": [{ "index": index, "custom": { "input": "" } }] })
                }),
                chat_delta_path_custom_tool_input,
            ),
        }
    }

    /// ENC-8: function arguments go out with integer-valued floats rewritten; a partial JSON
    /// fragment and custom tool input stay verbatim.
    fn wire_arguments(self, arguments: &str) -> Cow<'_, str> {
        match self {
            Self::Tool {
                tool_type: ToolCallType::Custom,
                ..
            } => Cow::Borrowed(arguments),
            _ => integerize_tool_call_arguments_json(arguments),
        }
    }
}

fn is_legacy_function_call(tool_type: ToolCallType, extra_body: &HashMap<String, Value>) -> bool {
    tool_type == ToolCallType::Function
        && extra_body
            .get(CHAT_LEGACY_FUNCTION_CALL_EXTRA_KEY)
            .and_then(Value::as_bool)
            == Some(true)
}

fn node_extra_body(node: &Node) -> &HashMap<String, Value> {
    match node {
        Node::Text { extra_body, .. }
        | Node::Image { extra_body, .. }
        | Node::Audio { extra_body, .. }
        | Node::File { extra_body, .. }
        | Node::Refusal { extra_body, .. }
        | Node::Reasoning { extra_body, .. }
        | Node::ToolCall { extra_body, .. }
        | Node::ProviderItem { extra_body, .. }
        | Node::ToolResult { extra_body, .. }
        | Node::NextDownstreamEnvelopeExtra { extra_body } => extra_body,
    }
}

impl ChatStreamEncoder {
    #[inline]
    pub(super) fn has_node(&self, node_index: u32) -> bool {
        if node_index == 0 {
            self.node0.is_some()
        } else {
            self.nodes.contains_key(&node_index)
        }
    }

    #[inline]
    pub(super) fn node_get(&self, node_index: u32) -> Option<&NodeState> {
        if node_index == 0 {
            self.node0.as_ref()
        } else {
            self.nodes.get(&node_index)
        }
    }

    #[inline]
    pub(super) fn node_get_mut(&mut self, node_index: u32) -> Option<&mut NodeState> {
        if node_index == 0 {
            self.node0.as_mut()
        } else {
            self.nodes.get_mut(&node_index)
        }
    }

    #[inline]
    fn take_node(&mut self, node_index: u32) -> NodeState {
        if node_index == 0 {
            self.node0.take().unwrap_or_default()
        } else {
            self.nodes.remove(&node_index).unwrap_or_default()
        }
    }

    #[inline]
    fn put_node(&mut self, node_index: u32, state: NodeState) {
        if node_index == 0 {
            self.node0 = Some(state);
        } else {
            self.nodes.insert(node_index, state);
        }
    }

    pub(super) async fn on_node_start(
        &mut self,
        node_index: u32,
        header: NodeHeader,
        extra_body: HashMap<String, Value>,
    ) -> AppResult<()> {
        let mut state = self.take_node(node_index);
        let result = self.start_node(&mut state, &header, &extra_body).await;
        self.put_node(node_index, state);
        result
    }

    pub(super) async fn on_node_delta(
        &mut self,
        node_index: u32,
        delta: NodeDelta,
        extra_body: HashMap<String, Value>,
    ) -> AppResult<()> {
        // Ultra-hot in-place fast path for plain text deltas: avoids removing
        // and reinserting `NodeState` (and skips HashMap entirely for node 0).
        if extra_body.is_empty()
            && let NodeDelta::Text {
                ref logprobs,
                ref citations,
                ref content,
                ..
            } = delta
            && logprobs.is_none()
            && citations.is_empty()
            && self
                .wire
                .try_fast_field_delta("content", content, &extra_body)
                .await?
        {
            let state = if node_index == 0 {
                self.node0.get_or_insert_with(NodeState::default)
            } else {
                self.nodes.entry(node_index).or_default()
            };
            state.text.push_plain(content, &mut self.text_chars);
            return Ok(());
        }
        self.wire.stash_choice_extra(&extra_body);
        let mut state = self.take_node(node_index);
        let result = match delta {
            NodeDelta::Text {
                logprobs,
                citations,
                content,
                ..
            } => {
                self.on_text_delta(&mut state.text, content, citations, logprobs, &extra_body)
                    .await
            }
            NodeDelta::Refusal { logprobs, content } => {
                self.on_refusal_delta(&mut state.text, content, logprobs, &extra_body)
                    .await
            }
            NodeDelta::Reasoning {
                metadata,
                content,
                encrypted,
                summary,
                source,
            } => {
                let fields = ReasoningFields {
                    metadata: &metadata,
                    item_id: metadata.item_id.as_deref(),
                    content: content.as_deref(),
                    summary: summary.as_deref(),
                    encrypted: encrypted.as_ref(),
                    source: source.as_deref(),
                };
                self.on_reasoning_delta(&mut state.reasoning, fields, &extra_body)
                    .await
            }
            NodeDelta::ToolCallArguments { arguments } => match state.call {
                Some(shape) => {
                    let wire = if state.arguments.is_empty() {
                        shape.wire_arguments(&arguments)
                    } else {
                        Cow::Borrowed(arguments.as_str())
                    };
                    state.arguments.push_str(&arguments);
                    if let CallShape::Tool { index, tool_type } = shape
                        && !wire.is_empty()
                        && state.call_header.is_none()
                        && self
                            .wire
                            .try_fast_tool_arguments_delta(
                                index,
                                tool_type == ToolCallType::Custom,
                                &wire,
                                &extra_body,
                            )
                            .await?
                    {
                        Ok(())
                    } else {
                        self.send_arguments(state.call_header.take(), shape, &wire, &extra_body)
                            .await
                    }
                }
                None => Ok(()),
            },
            // Media validation admits audio fragments of `message.audio` nodes alone.
            NodeDelta::Audio {
                metadata,
                source: AudioSource::Base64 { data, .. },
            } => match &mut state.message_audio {
                Some(progress) => {
                    let audio = progress.unsent(
                        &data,
                        metadata.transcript.as_deref(),
                        metadata.reference_id.as_deref(),
                        metadata.expires_at,
                        false,
                    );
                    self.send_audio(audio, &extra_body).await
                }
                None => Ok(()),
            },
            NodeDelta::Image { .. }
            | NodeDelta::Audio { .. }
            | NodeDelta::File { .. }
            | NodeDelta::ProviderItem { .. } => Ok(()),
        };
        self.put_node(node_index, state);
        result
    }

    pub(super) async fn on_node_done(&mut self, node_index: u32, node: &Node) -> AppResult<()> {
        let mut state = self.take_node(node_index);
        let result = self.complete_node(&mut state, node).await;
        self.put_node(node_index, state);
        result
    }

    /// STR-8b: a node first seen in `ResponseDone.output` gets its whole lifecycle there.
    pub(super) async fn emit_unannounced(&mut self, node: &Node) -> AppResult<()> {
        let mut state = NodeState::default();
        self.start_node(&mut state, &NodeHeader::from(node), node_extra_body(node))
            .await?;
        self.complete_node(&mut state, node).await
    }

    /// Selects the native shape of a node from its header and `NodeStart` members.
    async fn start_node(
        &mut self,
        state: &mut NodeState,
        header: &NodeHeader,
        extra_body: &HashMap<String, Value>,
    ) -> AppResult<()> {
        // DC6: the native members of the frame that started the node join its first chunk.
        self.wire.stash_choice_extra(extra_body);
        self.wire.stash_delta_extra(
            extra_body
                .get(CHAT_DELTA_EXTRA_BODY_KEY)
                .and_then(Value::as_object)
                .into_iter()
                .flatten(),
        );
        state.generated_image = matches!(header, NodeHeader::Image {metadata, role:crate::urp::OrdinaryRole::Assistant,..} if metadata.generated_image);
        match header {
            NodeHeader::NextDownstreamEnvelopeExtra => {
                // CTL-5: the members modify the next delta.
                state.emitted |= extra_body.keys().any(|key| !is_internal_key(key));
                self.wire.stash_delta_extra(extra_body);
            }
            NodeHeader::ToolCall {
                tool_type,
                call_id,
                name,
                ..
            } => {
                self.open_call(state, *tool_type, call_id, name, extra_body)
                    .await?;
            }
            NodeHeader::Text {
                phase: Some(phase), ..
            } => self.wire.set_delta_member("phase", json!(phase)),
            NodeHeader::Audio { metadata, .. }
                if metadata.generated_audio || is_message_audio(extra_body) =>
            {
                state.message_audio = Some(Box::new(AudioProgress::new(metadata)));
            }
            _ => {}
        }
        Ok(())
    }

    /// STR-15: every fragment of `node` that no earlier event emitted. Completing a node again
    /// with the same content emits nothing.
    async fn complete_node(&mut self, state: &mut NodeState, node: &Node) -> AppResult<()> {
        match node {
            Node::Text { .. } | Node::Refusal { .. } => {
                self.complete_text(&mut state.text, node).await
            }
            Node::Reasoning { .. } => self.complete_reasoning(&mut state.reasoning, node).await,
            Node::ToolCall {
                tool_type,
                call_id,
                name,
                arguments,
                extra_body,
                ..
            } => {
                let shape = match state.call {
                    Some(shape) => shape,
                    None => {
                        self.open_call(state, *tool_type, call_id, name, extra_body)
                            .await?
                    }
                };
                // Arguments that diverged from the emitted prefix cannot be retracted.
                let Some(suffix) = arguments
                    .strip_prefix(state.arguments.as_str())
                    .filter(|suffix| !suffix.is_empty())
                else {
                    if let Some(header) = state.call_header.take() {
                        self.wire.call_delta(header, &HashMap::new(), None).await?;
                    }
                    return Ok(());
                };
                let wire = if state.arguments.is_empty() {
                    shape.wire_arguments(suffix)
                } else {
                    Cow::Borrowed(suffix)
                };
                self.send_arguments(state.call_header.take(), shape, &wire, &HashMap::new())
                    .await?;
                state.arguments.push_str(suffix);
                Ok(())
            }
            Node::Audio {
                metadata,
                source: AudioSource::Base64 { data, .. },
                extra_body,
                ..
            } if metadata.generated_audio || is_message_audio(extra_body) => {
                let mut audio = state
                    .message_audio
                    .get_or_insert_with(Default::default)
                    .unsent(
                        data,
                        metadata.transcript.as_deref(),
                        metadata.reference_id.as_deref(),
                        metadata.expires_at,
                        true,
                    );
                if !state.emitted {
                    state.emitted = true;
                    audio.extend(super::wire_members(extra_body.iter().filter(|(key, _)| {
                        !matches!(key.as_str(), "data" | "transcript" | "id" | "expires_at")
                    })));
                }
                self.send_audio(audio, &HashMap::new()).await
            }
            Node::Image { .. } | Node::File { .. } | Node::Audio { .. } if !state.emitted => {
                state.emitted = true;
                let delta = encode_assistant_chat_message_from_nodes(std::slice::from_ref(node));
                self.wire.delta(Value::Object(delta)).await
            }
            Node::ProviderItem {
                origin_protocol: ProviderProtocol::ChatCompletion,
                ..
            } if !state.emitted => {
                state.emitted = true;
                let mut delta =
                    encode_assistant_chat_message_from_nodes(std::slice::from_ref(node));
                // Streamed audio without data completes as a reference-only `message.audio`.
                if let Some(progress) = &mut state.message_audio
                    && let Some(Value::Object(mut audio)) = delta.remove("audio")
                {
                    let transcript = audio.remove("transcript");
                    let id = audio.remove("id");
                    let expires_at = audio.remove("expires_at");
                    audio.extend(progress.unsent(
                        "",
                        transcript.as_ref().and_then(Value::as_str),
                        id.as_ref().and_then(Value::as_str),
                        expires_at.as_ref().and_then(Value::as_i64),
                        true,
                    ));
                    return self.send_audio(audio, &HashMap::new()).await;
                }
                let delta = self.wire.with_pending_extra(Value::Object(delta));
                self.wire.delta(delta).await
            }
            Node::NextDownstreamEnvelopeExtra { extra_body } if !state.emitted => {
                state.emitted = true;
                self.wire.stash_delta_extra(extra_body);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Sends `message.audio` members with the event's native delta members, when any remain.
    async fn send_audio(
        &mut self,
        audio: Map<String, Value>,
        event_extra: &HashMap<String, Value>,
    ) -> AppResult<()> {
        let delta = if audio.is_empty() {
            json!({})
        } else {
            object("audio", Value::Object(audio))
        };
        let delta = self.wire.with_event_extra(delta, event_extra);
        if delta.as_object().is_some_and(Map::is_empty) {
            return Ok(());
        }
        if let Some(with_reason) = event_extra
            .get(CHAT_AUDIO_TAIL_EXTRA_KEY)
            .and_then(Value::as_bool)
        {
            self.wire.defer_audio_tail(delta, with_reason);
            return Ok(());
        }
        self.wire.delta(delta).await
    }

    /// Emits a call header and fixes the call shape (CHAT-7, CHAT-7a, PC2.9).
    async fn open_call(
        &mut self,
        state: &mut NodeState,
        tool_type: ToolCallType,
        call_id: &str,
        name: &str,
        extra_body: &HashMap<String, Value>,
    ) -> AppResult<CallShape> {
        let shape = if is_legacy_function_call(tool_type, extra_body) {
            self.saw_function_call = true;
            CallShape::LegacyFunction
        } else {
            self.saw_tool_call = true;
            let index = self.next_tool_index;
            self.next_tool_index += 1;
            CallShape::Tool { index, tool_type }
        };
        state.call = Some(shape);
        let header = shape.header(call_id, name);
        if self.wire.group_calls()
            && extra_body.get(CHAT_CALL_CHUNK_EXTRA_KEY) == Some(&Value::Bool(true))
        {
            state.call_header = Some(header);
        } else {
            self.wire.call_delta(header, extra_body, None).await?;
        }
        Ok(shape)
    }

    async fn send_arguments(
        &mut self,
        header: Option<Value>,
        shape: CallShape,
        arguments: &str,
        event_extra: &HashMap<String, Value>,
    ) -> AppResult<()> {
        let (delta, patch) = shape.arguments(header);
        self.wire
            .call_delta(delta, event_extra, Some((arguments, patch)))
            .await
    }
}
