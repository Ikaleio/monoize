//! Downstream Anthropic Messages SSE encoder (MSG-1 through MSG-8, PM9 through PM12a, DM5a
//! through DM11).
//!
//! `MessagesStreamEncoder` owns every cross-event state of one downstream stream: the message
//! envelope, the wire state of each announced node that has a block, and the queue that keeps
//! block order equal to node order.

mod blocks;
mod envelope;
mod lifecycle;
mod nodes;
mod wire;

use crate::error::AppResult;
use crate::payload::sse::WireEvent as Event;
use crate::urp::decode::remove_untrusted_internal_keys;
use crate::urp::encode::anthropic::{
    input_only_media_type, messages_response_id, validate_complete_tool_inputs,
    validate_response_node, validate_response_nodes,
};
use crate::urp::stream_encode::{StreamEncodeOptions, StreamEncoder};
use crate::urp::tool_signature::SignatureProjection;
use crate::urp::{
    MESSAGES_STREAM_REQUEST_MODEL_EXTRA_KEY, NodeDelta, NodeHeader, ProviderProtocol, UrpResponse,
    UrpStreamEvent, Usage, is_internal_control,
};
use nodes::NodeState;
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use tokio::sync::mpsc;
use wire::Wire;

pub(crate) struct MessagesStreamEncoder {
    wire: Wire,
    options: StreamEncodeOptions,
    /// RECON-8 replay option: a block opens only at its `NodeDone`, from the complete node,
    /// because a replayed `NodeStart` carries no wire members (STR-14). A replayed response
    /// without content still forms a message.
    replay: bool,
    /// `message_stop` or an `error` frame ended the stream; later events are dropped.
    terminated: bool,
    message_id: Option<String>,
    /// The latest usage snapshot (PM12a).
    usage: Option<Usage>,
    /// Wire members for `message_start` (CTL-5).
    envelope_extra: HashMap<String, Value>,
    message_started: bool,
    saw_tool_use: bool,
    saw_refusal: bool,
    /// The wire state of each node that has a Messages block.
    nodes: HashMap<u32, NodeState>,
    image_blocks: std::collections::HashSet<u32>,
    /// The nodes whose blocks have not ended, in announcement order (DM9a). An open block always
    /// belongs to the front node. A node without a block never enters, so it delays no other.
    pending_nodes: VecDeque<u32>,
    /// The wire index of the next block (PM9a).
    next_block_index: u32,
}

impl MessagesStreamEncoder {
    pub(crate) fn new(tx: mpsc::Sender<Event>, options: StreamEncodeOptions) -> Self {
        Self {
            wire: Wire::new(tx, options.wire.sse_max_frame_length),
            options,
            replay: false,
            terminated: false,
            message_id: None,
            usage: None,
            envelope_extra: HashMap::new(),
            message_started: false,
            saw_tool_use: false,
            saw_refusal: false,
            nodes: HashMap::new(),
            image_blocks: Default::default(),
            pending_nodes: VecDeque::new(),
            next_block_index: 0,
        }
    }

    async fn on_provider_control(
        &mut self,
        protocol: &str,
        event_name: &str,
        mut data: Value,
    ) -> AppResult<()> {
        if protocol == "messages"
            && !is_internal_control(event_name)
            && !event_name.contains(['\r', '\n'])
            && !matches!(
                event_name,
                "message_start"
                    | "content_block_start"
                    | "content_block_delta"
                    | "content_block_stop"
                    | "message_delta"
                    | "message_stop"
                    | "error"
            )
        {
            // A control event after `ResponseStart` belongs inside the message.
            if self.message_id.is_some() {
                self.ensure_message_start().await?;
            }
            remove_untrusted_internal_keys(&mut data);
            self.wire.named_event(event_name, data).await?;
        }
        Ok(())
    }
}

impl StreamEncoder for MessagesStreamEncoder {
    fn signature_projection() -> Option<SignatureProjection> {
        Some(SignatureProjection::for_messages())
    }

    /// RECON-8: a failed response replays as its native error alone. Output that a Messages
    /// response cannot represent ends the replay with the native error before `message_start`.
    async fn begin_replay(&mut self, response: &UrpResponse) -> AppResult<()> {
        self.replay = true;
        if let Some(body) = response
            .outcome
            .as_ref()
            .and_then(|outcome| outcome.failure_body(true))
        {
            return self.emit_failure(body).await;
        }
        if let Err(message) = validate_response_nodes(&response.output)
            .and_then(|()| validate_complete_tool_inputs(&response.output))
        {
            return self.wire.media_error(message).await;
        }
        // A replayed `ResponseStart` has no usage, yet `message_start` reports it.
        self.usage.clone_from(&response.usage);
        Ok(())
    }

    async fn on_event(&mut self, mut event: UrpStreamEvent) -> AppResult<()> {
        if self.terminated {
            return Ok(());
        }
        match &mut event {
            UrpStreamEvent::NodeStart {
                node_index, header, ..
            } => {
                if let NodeHeader::Image {
                    id: Some(_),
                    role: crate::urp::OrdinaryRole::Assistant,
                    metadata,
                } = header
                    && metadata.generated_image
                {
                    self.image_blocks.insert(*node_index);
                    *header = NodeHeader::from(&crate::urp::Node::text(
                        crate::urp::OrdinaryRole::Assistant,
                        String::new(),
                    ));
                }
            }
            UrpStreamEvent::NodeDelta {
                node_index,
                delta: NodeDelta::Image { .. },
                ..
            } if self.image_blocks.contains(node_index) => return Ok(()),
            UrpStreamEvent::NodeDone {
                node_index, node, ..
            } => {
                self.image_blocks.remove(node_index);
                render_image_text(node);
            }
            UrpStreamEvent::ResponseDone { output, .. } => {
                for entry in output {
                    render_image_text(&mut entry.node);
                }
            }
            _ => {}
        }
        if let Err(message) = validate_media_event(&event) {
            return self.wire.media_error(message).await;
        }
        match event {
            UrpStreamEvent::ResponseStart {
                usage,
                id,
                model,
                extra_body,
                ..
            } => {
                self.message_id = Some(messages_response_id(&id));
                // Expose a native fallback only when the channel sent the logical model.
                if extra_body
                    .get(MESSAGES_STREAM_REQUEST_MODEL_EXTRA_KEY)
                    .and_then(Value::as_str)
                    == Some(self.options.logical_model.as_str())
                    && !model.trim().is_empty()
                {
                    self.options.logical_model = model;
                }
                if usage.is_some() {
                    self.usage = usage;
                }
                self.add_envelope_extra(&extra_body);
                Ok(())
            }
            UrpStreamEvent::NodeStart {
                node_index,
                header,
                extra_body,
            } => self.on_node_start(node_index, header, extra_body).await,
            UrpStreamEvent::NodeDelta {
                node_index,
                delta,
                usage,
                extra_body,
            } => {
                if usage.is_some() {
                    self.usage = usage;
                }
                self.on_node_delta(node_index, delta, extra_body).await
            }
            UrpStreamEvent::NodeDone {
                node_index,
                node,
                usage,
                ..
            } => {
                if usage.is_some() {
                    self.usage = usage;
                }
                self.on_node_done(node_index, node).await
            }
            UrpStreamEvent::ResponseDone {
                outcome,
                finish_reason,
                usage,
                output,
                extra_body,
            } => {
                self.on_response_done(outcome, finish_reason, usage, output, extra_body)
                    .await
            }
            UrpStreamEvent::ProviderControl {
                protocol,
                event_name,
                data,
                ..
            } => self.on_provider_control(&protocol, &event_name, data).await,
            UrpStreamEvent::Error {
                code,
                message,
                detail,
                extra_body,
            } => self.on_error(code, message, &detail, extra_body).await,
        }
    }

    /// An input that ends without `ResponseDone` gets no synthesized terminal.
    async fn finish(&mut self) -> AppResult<()> {
        Ok(())
    }
}

/// Top-level media and tool results have no Messages response block; they end the stream
/// with the native error (MSG-8).
fn validate_media_event(event: &UrpStreamEvent) -> Result<(), String> {
    let kind = match event {
        UrpStreamEvent::NodeStart { header, .. } => match header {
            NodeHeader::Image { .. } => "image",
            NodeHeader::File { .. } => "document",
            NodeHeader::Audio { .. } => "audio",
            NodeHeader::ToolResult { .. } => "tool_result",
            NodeHeader::ProviderItem {
                origin_protocol: ProviderProtocol::Messages,
                item_type,
                ..
            } if input_only_media_type(item_type) => item_type.as_str(),
            _ => return Ok(()),
        },
        UrpStreamEvent::NodeDelta { delta, .. } => match delta {
            NodeDelta::Image { .. } => "image",
            NodeDelta::File { .. } => "document",
            NodeDelta::Audio { .. } => "audio",
            _ => return Ok(()),
        },
        UrpStreamEvent::NodeDone { node, .. } => return validate_response_node(node),
        UrpStreamEvent::ResponseDone { output, .. } => {
            return output
                .iter()
                .try_for_each(|entry| validate_response_node(&entry.node));
        }
        _ => return Ok(()),
    };
    Err(format!(
        "Messages responses cannot represent top-level {kind} content"
    ))
}

fn render_image_text(node: &mut crate::urp::Node) {
    if let Some(text) = crate::urp::image_generation::messages::render(node) {
        *node = crate::urp::Node::text(crate::urp::OrdinaryRole::Assistant, text);
    }
}
