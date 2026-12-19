//! The decoder state and event delivery.

use super::super::{EventTx, StreamDecodeRequest};
use super::errors::native_error;
use super::item::OutputItem;
use crate::urp::stream_metrics::{
    StreamRuntimeMetrics, StreamTerminalError, record_stream_terminal_error,
    record_stream_upstream_terminal_error,
};
use crate::urp::{Node, NodeDelta, NodeHeader, UrpStreamEvent};
use axum::http::StatusCode;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::Mutex;

/// What the frame loop does after one frame.
pub(super) enum Flow {
    Continue,
    /// The stream ended: a terminal response went out, or the upstream sent `[DONE]`.
    End,
    /// A terminal error went out; nothing follows.
    Stop,
}

/// Each item or part gets a stable node index when its lifecycle starts.
pub(super) struct ResponsesStreamDecoder {
    tx: EventTx,
    pub(super) metrics: Option<Arc<Mutex<StreamRuntimeMetrics>>>,
    pub(super) started_at: Option<Instant>,
    pub(super) pending_event: Option<Instant>,
    pub(super) pending_text: Option<Instant>,
    /// Model of the downstream request, used when the upstream names none.
    pub(super) request_model: String,
    /// Envelope members of the downstream request for the first upstream message item.
    pub(super) pending_request_envelope: Option<HashMap<String, Value>>,
    pub(super) response_id: String,
    pub(super) start_sent: bool,
    /// A `discard_partial_items` interrupt stands for this turn (PR6c).
    pub(super) discard_requested: bool,
    pub(super) items: BTreeMap<u64, OutputItem>,
    /// Node index and id of every image from an `image_generation.completed` event; such an
    /// image belongs to no output item.
    pub(super) standalone_images: Vec<(u32, Option<String>)>,
    pub(super) audio_mime: Option<&'static str>,
    next_node_index: u32,
    /// Name of the upstream terminal event whose `ResponseDone` went out.
    pub(super) terminal_event: Option<String>,
    /// Visible text/refusal bytes accumulated locally and flushed once at
    /// stream termination instead of locking `metrics` on every token delta.
    pub(super) pending_visible_output_bytes: u64,
}

impl ResponsesStreamDecoder {
    pub(super) fn new(
        urp: &StreamDecodeRequest,
        mut pending_request_envelope: Option<HashMap<String, Value>>,
        tx: EventTx,
        started_at: Option<Instant>,
        metrics: Option<Arc<Mutex<StreamRuntimeMetrics>>>,
    ) -> Self {
        // History provenance belongs to the input item, not the next output.
        // The upstream item can still supply its own author and Codex metadata.
        if let Some(extra) = &mut pending_request_envelope {
            extra.remove("agent");
            extra.remove("internal_chat_message_metadata_passthrough");
        }
        Self {
            tx,
            metrics,
            started_at,
            pending_event: started_at,
            pending_text: started_at,
            request_model: urp.model.clone(),
            pending_request_envelope: pending_request_envelope.filter(|extra| !extra.is_empty()),
            response_id: format!("resp_{}", uuid::Uuid::new_v4()),
            start_sent: false,
            discard_requested: false,
            items: BTreeMap::new(),
            standalone_images: Vec::new(),
            audio_mime: urp
                .audio_output_format
                .as_deref()
                .and_then(crate::urp::media::audio_mime_for_format),
            next_node_index: 0,
            terminal_event: None,
            pending_visible_output_bytes: 0,
        }
    }

    pub(super) async fn flush_visible_output_bytes(&mut self) {
        let bytes = std::mem::take(&mut self.pending_visible_output_bytes);
        if bytes == 0 {
            return;
        }
        if let Some(metrics) = self.metrics.as_ref() {
            let mut guard = metrics.lock().await;
            guard.visible_output_bytes = guard.visible_output_bytes.saturating_add(bytes);
        }
    }

    /// The `output_index` of an event. Without one, the item id selects the item, an unknown
    /// id opens the next position, and an event without either continues the latest item.
    pub(super) fn output_index(&self, data: &Value) -> u64 {
        if let Some(index) = data.get("output_index").and_then(Value::as_u64) {
            return index;
        }
        let latest = self.items.keys().next_back().copied();
        let Some(id) = data
            .get("item_id")
            .or_else(|| data.pointer("/item/id"))
            .and_then(Value::as_str)
        else {
            return latest.unwrap_or(0);
        };
        self.items
            .iter()
            .find(|(_, item)| item.id.as_deref() == Some(id))
            .map_or_else(|| latest.map_or(0, |index| index + 1), |(&index, _)| index)
    }

    pub(super) fn item(&mut self, output_index: u64) -> &mut OutputItem {
        self.items.entry(output_index).or_default()
    }

    pub(super) fn allocate(&mut self) -> u32 {
        let node_index = self.next_node_index;
        self.next_node_index += 1;
        node_index
    }

    /// Announces the envelope control node of an item once, before the item's first node,
    /// when the item has envelope members.
    fn push_control(&mut self, output_index: u64, events: &mut Vec<UrpStreamEvent>) {
        let item = self.items.entry(output_index).or_default();
        if item.control.is_some() {
            return;
        }
        let mut extra_body = item.extra.clone();
        if item.is_reasoning()
            && !extra_body.contains_key("id")
            && let Some(id) = &item.id
        {
            extra_body.insert("id".to_string(), Value::String(id.clone()));
        }
        if extra_body.is_empty() {
            return;
        }
        let node_index = self.next_node_index;
        self.next_node_index += 1;
        item.control = Some(node_index);
        events.push(UrpStreamEvent::NodeStart {
            node_index,
            header: NodeHeader::NextDownstreamEnvelopeExtra,
            extra_body: extra_body.clone(),
        });
        events.push(UrpStreamEvent::NodeDone {
            node_index,
            node: Node::NextDownstreamEnvelopeExtra {
                extra_body: extra_body.clone(),
            },
            usage: None,
            extra_body,
        });
    }

    /// The node index of an item's own node, allocated on first use. Image-generation progress
    /// events may use it before the item starts, since encoders forward them from their own
    /// members.
    pub(super) fn item_node_index(&mut self, output_index: u64) -> u32 {
        if let Some(node_index) = self
            .items
            .get(&output_index)
            .and_then(|item| item.node_index)
        {
            return node_index;
        }
        let node_index = self.allocate();
        self.item(output_index).node_index = Some(node_index);
        node_index
    }

    /// Starts the node of a non-message item.
    pub(super) fn start_item_node(
        &mut self,
        output_index: u64,
        header: NodeHeader,
        extra_body: HashMap<String, Value>,
        events: &mut Vec<UrpStreamEvent>,
    ) -> u32 {
        self.push_control(output_index, events);
        let node_index = self.item_node_index(output_index);
        self.item(output_index).started = true;
        events.push(UrpStreamEvent::NodeStart {
            node_index,
            header,
            extra_body,
        });
        node_index
    }

    /// Starts the node of one message content part.
    pub(super) fn start_content_node(
        &mut self,
        output_index: u64,
        content_index: u64,
        header: NodeHeader,
        mut extra_body: HashMap<String, Value>,
        events: &mut Vec<UrpStreamEvent>,
    ) -> u32 {
        self.push_control(output_index, events);
        let node_index = self.allocate();
        let item = self.item(output_index);
        if let Some(agent) = item.added_agent.take() {
            super::frame::put_agent(&mut extra_body, "response.output_item.added", agent);
        }
        let part = item.content.entry(content_index).or_default();
        if let Some(agent) = part.added_agent.take() {
            super::frame::put_agent(&mut extra_body, "response.content_part.added", agent);
        }
        part.node_index = Some(node_index);
        events.push(UrpStreamEvent::NodeStart {
            node_index,
            header,
            extra_body,
        });
        node_index
    }

    pub(super) fn pop_local(&mut self) -> Option<UrpStreamEvent> {
        self.tx.pop_local()
    }

    pub(super) fn is_closed(&self) -> bool {
        self.tx.is_closed()
    }

    /// Sends an event outside the node lifecycle (start, controls, errors) as is.
    pub(super) async fn send(&mut self, event: UrpStreamEvent) {
        let _ = self.tx.send(event).await;
    }

    pub(super) async fn send_all(&mut self, events: Vec<UrpStreamEvent>) {
        for event in events {
            match &event {
                UrpStreamEvent::NodeDelta {
                    delta: NodeDelta::Text { content, .. } | NodeDelta::Refusal { content, .. },
                    ..
                } if !content.is_empty() => {
                    self.pending_visible_output_bytes = self
                        .pending_visible_output_bytes
                        .saturating_add(crate::payload::text_len(content) as u64);
                }
                _ => {}
            }
            self.send(event).await;
        }
    }

    /// Ends the stream with an upstream protocol violation.
    pub(super) async fn protocol_error(
        &mut self,
        code: &str,
        message: String,
        param: Option<&str>,
        extra_body: HashMap<String, Value>,
    ) -> Flow {
        self.flush_visible_output_bytes().await;
        self.send(UrpStreamEvent::Error {
            code: Some(code.to_string()),
            message: message.clone(),
            detail: Box::default(),
            extra_body,
        })
        .await;
        let terminal = StreamTerminalError {
            code: code.to_string(),
            message,
            http_status: StatusCode::BAD_GATEWAY.as_u16(),
            error_type: Some("upstream_protocol_error".to_string()),
            param: param.map(str::to_string),
        };
        record_stream_terminal_error(&self.metrics, code, terminal).await;
        Flow::Stop
    }

    /// Ends the stream with a native error envelope; `label` names it in the metrics.
    pub(super) async fn fail_native(
        &mut self,
        label: &str,
        event_name: &str,
        data: &Value,
        reported: bool,
    ) -> Flow {
        self.flush_visible_output_bytes().await;
        let mut error = native_error(event_name, data, reported);
        super::frame::retain_agent(&mut error.extra_body, "error", data);
        self.send(UrpStreamEvent::Error {
            code: error.code,
            message: error.message,
            detail: Box::new(error.detail),
            extra_body: error.extra_body,
        })
        .await;
        record_stream_upstream_terminal_error(
            &self.metrics,
            label,
            error.terminal,
            None,
            None,
            error.reported_error,
        )
        .await;
        Flow::Stop
    }
}
