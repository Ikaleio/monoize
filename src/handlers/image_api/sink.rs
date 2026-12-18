use super::*;
use crate::urp::stream_decode::openai_image::image_event_created_at;

/// Downstream SSE event family for one streaming Image API request
/// (`image-api-proxy.spec.md` §1).
#[derive(Clone, Copy)]
pub(super) enum ImageStreamEventFamily {
    Generation,
    Edit,
}

impl ImageStreamEventFamily {
    fn partial_event_name(self) -> &'static str {
        match self {
            Self::Generation => "image_generation.partial_image",
            Self::Edit => "image_edit.partial_image",
        }
    }

    fn completed_event_name(self) -> &'static str {
        match self {
            Self::Generation => "image_generation.completed",
            Self::Edit => "image_edit.completed",
        }
    }
}

/// Downstream frame sink for one §5.5 streaming Image API sub-request. Send
/// failures are ignored: a disconnected client must not fail the upstream
/// collection, billing, or logging that the executor still has to finish.
pub(super) struct ImageStreamSink {
    family: ImageStreamEventFamily,
    tx: mpsc::Sender<Event>,
    ready: Option<tokio::sync::oneshot::Sender<AppResult<()>>>,
    native_stream: bool,
    partial_frames_emitted: u64,
    completed_frames_emitted: u64,
}

impl ImageStreamSink {
    pub(super) fn new(
        family: ImageStreamEventFamily,
        tx: mpsc::Sender<Event>,
        ready: tokio::sync::oneshot::Sender<AppResult<()>>,
    ) -> Self {
        Self {
            family,
            tx,
            ready: Some(ready),
            native_stream: false,
            partial_frames_emitted: 0,
            completed_frames_emitted: 0,
        }
    }

    pub(super) fn accept_upstream(&mut self, native_stream: bool) {
        self.native_stream = native_stream;
        if let Some(ready) = self.ready.take() {
            let _ = self.tx.try_send(Event::Bytes(bytes::Bytes::from_static(
                crate::payload::sse::HEARTBEAT,
            )));
            let _ = ready.send(Ok(()));
        }
    }

    /// IS7: true once any partial or completed frame reached the client.
    fn frames_emitted(&self) -> bool {
        self.partial_frames_emitted > 0 || self.completed_frames_emitted > 0
    }

    async fn send_frame(&self, event_name: &str, payload: Value) -> AppResult<()> {
        crate::urp::stream_helpers::send_named_sse_json(&self.tx, event_name, payload).await
    }

    /// IS3: one partial frame per canonical Base64 image delta.
    pub(super) async fn send_partial(
        &mut self,
        source: &urp::ImageSource,
        extra_body: &HashMap<String, Value>,
    ) -> AppResult<()> {
        let urp::ImageSource::Base64 { data, media_type } = source else {
            return Ok(());
        };
        let event_name = self.family.partial_event_name();
        let mut payload = Map::new();
        payload.insert("type".to_string(), Value::String(event_name.to_string()));
        payload.insert("b64_json".to_string(), Value::String(data.clone()));
        if let Some(mime) = image_item_mime(Some(media_type), extra_body) {
            payload.insert("mime_type".into(), Value::String(mime.to_owned()));
        }
        let index = extra_body
            .get("partial_image_index")
            .and_then(Value::as_u64)
            .unwrap_or(self.partial_frames_emitted);
        payload.insert("partial_image_index".to_string(), Value::from(index));
        let created_at = image_event_created_at(extra_body)
            .unwrap_or_else(|| jiff::Timestamp::now().as_second());
        payload.insert("created_at".to_string(), Value::from(created_at));
        for key in ["output_format", "size", "quality", "background"] {
            if let Some(value) = extra_body.get(key) {
                payload.insert(key.to_string(), value.clone());
            }
        }
        self.partial_frames_emitted += 1;
        self.send_frame(event_name, Value::Object(payload)).await
    }

    /// Native image completions repeat cumulative request usage. Other protocols
    /// synthesize usage only on the last image. Accounting always runs once.
    pub(super) async fn send_completed(&mut self, resp: &urp::UrpResponse) -> AppResult<()> {
        let images = extract_images_from_response(resp);
        let total = images.len();
        for (position, image) in images.into_iter().enumerate() {
            let event_name = self.family.completed_event_name();
            let mut payload = image.generation.common_response_fields();
            let created_at = image
                .created_at
                .or(resp.created_at)
                .unwrap_or_else(|| jiff::Timestamp::now().as_second());
            image.write_item(&mut payload);
            payload.insert("type".to_string(), Value::String(event_name.to_string()));
            payload.insert("created_at".into(), Value::from(created_at));
            if (self.native_stream || position + 1 == total)
                && let Some(usage) = &resp.usage
            {
                payload.insert("usage".into(), image_usage_value(usage));
            }
            self.completed_frames_emitted += 1;
            self.send_frame(event_name, Value::Object(payload)).await?;
        }
        Ok(())
    }

    pub(super) async fn send_error(&mut self, err: AppError) {
        if let Some(ready) = self.ready.take() {
            let _ = ready.send(Err(err));
            return;
        }
        if self.native_stream && err.upstream_code.is_some() {
            let _ = self
                .send_frame(
                    "error",
                    json!({
                        "type": "error",
                        "code": err.upstream_code,
                        "message": err.message,
                        "param": err.param,
                    }),
                )
                .await;
            return;
        }
        let _ = self
            .send_frame(
                "error",
                json!({
                    "type": "error",
                    "error": {
                        "message": err.message,
                        "type": err.error_type,
                        "code": err.code,
                        "param": err.param,
                    }
                }),
            )
            .await;
    }
}

/// IS7 guard used at every attempt-failover decision inside the streaming
/// executor.
pub(super) fn sink_frames_emitted(sink: &Option<&mut ImageStreamSink>) -> bool {
    sink.as_ref().is_some_and(|sink| sink.frames_emitted())
}
