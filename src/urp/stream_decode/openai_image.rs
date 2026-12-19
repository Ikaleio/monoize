use super::{EventTx, StreamDecodeRequest};
use crate::error::{AppError, AppResult};
use crate::payload::sse::Frames;
use crate::urp::decode::openai_image::{
    apply_reported_output_format, image_media_type, mark_image_mime_type, parse_image_usage,
    reported_image_mime,
};
use crate::urp::stream_metrics::{
    StreamRuntimeMetrics, mark_stream_ttfb_if_needed, record_stream_done_sentinel,
    record_stream_terminal_event,
};
use crate::urp::{
    FinishReason, ImageSource, Node, NodeDelta, NodeHeader, OrdinaryRole, TerminalNode,
    UrpStreamEvent, Usage, is_internal_key,
};
use axum::http::StatusCode;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Mutex;

pub(super) async fn stream_image_to_urp_events_tx(
    urp: &StreamDecodeRequest,
    upstream_resp: reqwest::Response,
    tx: EventTx,
    mut started_at: Option<std::time::Instant>,
    runtime_metrics: Option<Arc<Mutex<StreamRuntimeMetrics>>>,
    idle_timeout_ms: u64,
) -> AppResult<()> {
    let mut decoder = ImageStreamDecoder::new(tx, urp.model.clone());
    let mut stream = Frames::new(upstream_resp, idle_timeout_ms, false);

    while let Some(ev) = stream.next().await.map_err(|error| error.into_app())? {
        mark_stream_ttfb_if_needed(&mut started_at, &runtime_metrics).await;
        if ev.data.is_done() {
            record_stream_done_sentinel(&runtime_metrics).await;
            break;
        }
        let data = ev.data.into_json().map_err(|(error, _)| {
            AppError::new(
                StatusCode::BAD_GATEWAY,
                "upstream_stream_decode_failed",
                error,
            )
        })?;
        let event_name = if ev.event.is_empty() || ev.event == "message" {
            data.get("type")
                .and_then(Value::as_str)
                .unwrap_or(&ev.event)
        } else {
            &ev.event
        };
        match event_name {
            "image_generation.partial_image"
            | "image_edit.partial_image"
            | "response.image_generation.partial_image" => {
                decoder.on_partial_image(event_name, &data).await?;
            }
            "image_generation.completed"
            | "image_edit.completed"
            | "response.image_generation.completed" => {
                decoder.on_completed(&data).await?;
            }
            "error" => {
                decoder.on_error(&data).await?;
                return Ok(());
            }
            _ => {}
        }
    }

    decoder.finish().await?;
    record_stream_terminal_event(&runtime_metrics, "response.completed", Some("stop")).await;
    Ok(())
}

/// Cross-event state of one upstream Images API stream.
struct ImageStreamDecoder {
    tx: EventTx,
    response_id: String,
    model: String,
    started_response: bool,
    completed_at: Option<i64>,
    output: Vec<TerminalNode>,
    next_node_index: u32,
    // OIU-S2b: partial frames and the completed node of one generation share
    // one node index; the completed event consumes the pending index so the
    // next generation allocates a fresh one.
    pending_node_index: Option<u32>,
    usage: Option<Usage>,
}

impl ImageStreamDecoder {
    fn new(tx: EventTx, model: String) -> Self {
        Self {
            tx,
            response_id: format!("resp_{}", uuid::Uuid::new_v4().simple()),
            model,
            started_response: false,
            completed_at: None,
            output: Vec::new(),
            next_node_index: 0,
            pending_node_index: None,
            usage: None,
        }
    }

    async fn send(&mut self, event: UrpStreamEvent) -> AppResult<()> {
        self.tx.send(event).await.map_err(send_failed)
    }

    async fn ensure_started(&mut self, created_at: Option<i64>) -> AppResult<()> {
        if self.started_response {
            return Ok(());
        }
        self.started_response = true;
        self.send(UrpStreamEvent::ResponseStart {
            usage: None,
            id: self.response_id.clone(),
            model: self.model.clone(),
            created_at,
            extra_body: HashMap::new(),
        })
        .await
    }

    fn allocate_node_index(&mut self) -> u32 {
        let index = self.next_node_index;
        self.next_node_index = self.next_node_index.saturating_add(1);
        index
    }

    async fn on_partial_image(&mut self, event_name: &str, payload: &Value) -> AppResult<()> {
        let reported_mime = reported_image_mime(payload);
        let extra_body = partial_image_extra_body(event_name, payload, reported_mime.as_deref());
        let Some(source) = image_source_from_payload(payload, reported_mime) else {
            return Ok(());
        };
        self.ensure_started(image_event_created_at(&extra_body))
            .await?;
        let node_index = match self.pending_node_index {
            Some(index) => index,
            None => {
                let index = self.allocate_node_index();
                self.pending_node_index = Some(index);
                index
            }
        };
        self.send(UrpStreamEvent::NodeDelta {
            node_index,
            delta: NodeDelta::Image { source },
            usage: None,
            extra_body,
        })
        .await
    }

    async fn on_completed(&mut self, payload: &Value) -> AppResult<()> {
        if let Some(parsed) = payload.get("usage").and_then(parse_image_usage) {
            self.usage = Some(parsed);
        }
        let extra_body = image_extra_body(payload);
        let Some(node) = image_node_from_payload(payload, &extra_body) else {
            return Ok(());
        };
        self.completed_at = image_event_created_at(&extra_body).or(self.completed_at);
        self.ensure_started(self.completed_at).await?;
        let node_index = match self.pending_node_index.take() {
            Some(index) => index,
            None => self.allocate_node_index(),
        };
        self.send(UrpStreamEvent::NodeStart {
            node_index,
            header: NodeHeader::from(&node),
            extra_body: extra_body.clone(),
        })
        .await?;
        self.send(UrpStreamEvent::NodeDone {
            node_index,
            node: node.clone(),
            usage: None,
            extra_body,
        })
        .await?;
        self.output.push(TerminalNode::streamed(node_index, node));
        Ok(())
    }

    async fn on_error(&mut self, value: &Value) -> AppResult<()> {
        let error = value.get("error").unwrap_or(value);
        let code = error
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or("upstream_image_error")
            .to_string();
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| "upstream image error".to_owned());
        self.send(UrpStreamEvent::Error {
            code: Some(code),
            message,
            detail: Box::default(),
            extra_body: HashMap::new(),
        })
        .await
    }

    async fn finish(self) -> AppResult<()> {
        if self.output.is_empty() {
            return Err(AppError::new(
                StatusCode::BAD_GATEWAY,
                "upstream_stream_missing_terminal",
                "upstream image stream ended without a completed image",
            ));
        }
        // A completed image always opened the response, so `ResponseStart` precedes this.
        let Self {
            mut tx,
            response_id,
            completed_at,
            output,
            usage,
            ..
        } = self;
        // A preview may have opened the response before the final image was created.
        let mut extra_body = HashMap::from([("id".to_string(), Value::String(response_id))]);
        if let Some(created_at) = completed_at {
            extra_body.insert("created_at".into(), Value::from(created_at));
        }
        tx.send(UrpStreamEvent::ResponseDone {
            outcome: None,
            finish_reason: Some(FinishReason::Stop),
            usage,
            output,
            extra_body,
        })
        .await
        .map_err(send_failed)
    }
}

fn send_failed(err: &'static str) -> AppError {
    AppError::new(
        StatusCode::BAD_GATEWAY,
        "stream_send_failed",
        err.to_string(),
    )
}

/// OpenAI uses `created_at`; compatible image providers can send `created` instead.
pub(crate) fn image_event_created_at(extra_body: &HashMap<String, Value>) -> Option<i64> {
    extra_body
        .get("created_at")
        .and_then(Value::as_i64)
        .or_else(|| extra_body.get("created").and_then(Value::as_i64))
}

fn image_source_from_payload(
    payload: &Value,
    reported_mime: Option<String>,
) -> Option<ImageSource> {
    let data = payload
        .get("b64_json")
        .or_else(|| payload.get("result"))
        .and_then(Value::as_str)?
        .trim();
    if data.is_empty() {
        return None;
    }
    Some(ImageSource::Base64 {
        media_type: image_media_type(
            reported_mime,
            payload.get("output_format").and_then(Value::as_str),
        ),
        data: data.to_string(),
    })
}

fn image_node_from_payload(payload: &Value, extra_body: &HashMap<String, Value>) -> Option<Node> {
    let reported_mime = reported_image_mime(payload);
    let source = image_source_from_payload(payload, reported_mime.clone())?;
    let mut image_generation =
        crate::urp::ImageGenerationMetadata::from_object(payload.as_object()?);
    apply_reported_output_format(&mut image_generation, reported_mime.as_deref());
    let mut extra_body = extra_body.clone();
    extra_body.insert(
        crate::urp::RESPONSES_IMAGE_GENERATION_CALL_EXTRA_KEY.to_string(),
        Value::Object(Default::default()),
    );
    Some(Node::Image {
        metadata: crate::urp::MediaMetadata {
            media_type: reported_mime,
            image_generation,
            ..Default::default()
        },

        id: payload
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| Some(crate::urp::synthetic_provider_item_id())),
        role: OrdinaryRole::Assistant,
        source,
        extra_body,
    })
}

fn image_extra_body(payload: &Value) -> HashMap<String, Value> {
    let known = [
        "type",
        "id",
        "b64_json",
        "result",
        "media_type",
        "mime_type",
        "output_format",
        "partial_image_index",
        "usage",
    ];
    let mut extra_body = payload
        .as_object()
        .map(|obj| {
            obj.iter()
                .filter(|(key, _)| {
                    !is_internal_key(key)
                        && !known.contains(&key.as_str())
                        && !crate::urp::ImageGenerationMetadata::KEYS.contains(&key.as_str())
                })
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect()
        })
        .unwrap_or_default();
    mark_image_mime_type(payload, &mut extra_body);
    extra_body
}

/// OIU-S2: partial-image `NodeDelta` extra fields keep `partial_image_index`
/// and `output_format` (unlike terminal image nodes, where they are header
/// data) so downstream encoders can rebuild the wire event.
fn partial_image_extra_body(
    event_name: &str,
    payload: &Value,
    reported_mime: Option<&str>,
) -> HashMap<String, Value> {
    let excluded = ["type", "b64_json", "result", "media_type", "mime_type"];
    let mut extra_body: HashMap<String, Value> = payload
        .as_object()
        .map(|obj| {
            obj.iter()
                .filter(|(key, _)| !is_internal_key(key) && !excluded.contains(&key.as_str()))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect()
        })
        .unwrap_or_default();
    mark_image_mime_type(payload, &mut extra_body);
    extra_body.insert(
        "provider_event_type".to_string(),
        Value::String(event_name.to_string()),
    );
    if !extra_body.contains_key("output_format") {
        let mut generation = crate::urp::ImageGenerationMetadata::default();
        apply_reported_output_format(&mut generation, reported_mime);
        if let Some(format) = generation.output_format {
            extra_body.insert("output_format".to_string(), Value::String(format));
        }
    }
    extra_body
}
