//! Writes SSE frames to the client, and to the capture of the request.

use crate::error::{AppError, AppResult};
use crate::payload::sse::WireEvent as Event;
use axum::http::StatusCode;
use serde_json::Value;
use tokio::sync::mpsc;

async fn send_sse_event(tx: &mpsc::Sender<Event>, event: Event) {
    // Downstream disconnects must not stop upstream decoding before terminal usage arrives.
    // A closed receiver never reopens, so only the send that first observes the close logs.
    if tx.is_closed() {
        return;
    }
    if let Err(err) = tx.send(event).await {
        tracing::debug!(
            error = %err,
            "downstream SSE receiver closed; continuing upstream drain"
        );
    }
}

pub(super) async fn send_plain_sse_data(tx: &mpsc::Sender<Event>, data: &str) -> AppResult<()> {
    let event = Event::plain(data);
    if let Some(capture) = crate::request_capture::current_sse_capture() {
        capture.record(format!("data: {data}\n\n")).await;
    }
    send_sse_event(tx, event).await;
    Ok(())
}

pub(super) async fn send_plain_sse_json(tx: &mpsc::Sender<Event>, data: &Value) -> AppResult<()> {
    send_sse_json(tx, None, data).await
}

async fn send_sse_json(
    tx: &mpsc::Sender<Event>,
    name: Option<&str>,
    data: &Value,
) -> AppResult<()> {
    let capture = crate::request_capture::current_sse_capture();
    if capture.is_none() && tx.is_closed() {
        return Ok(());
    }
    let encoded = if crate::payload::contains_large(data) {
        let data = data.clone();
        let name = name.map(str::to_owned);
        let payload = crate::payload::current().expect("large text has an owning payload");
        tokio::task::spawn_blocking(move || {
            Event::json_with_payload(name.as_deref(), &data, Some(&payload))
        })
        .await
        .map_err(std::io::Error::other)
        .and_then(|result| result)
    } else {
        Event::json_with_payload(name, data, None)
    };
    let event = encoded.map_err(|error| {
        AppError::new(
            StatusCode::BAD_GATEWAY,
            "stream_encode_failed",
            error.to_string(),
        )
    })?;
    if let Some(capture) = capture {
        match &event {
            Event::Bytes(bytes) => {
                capture
                    .record(String::from_utf8_lossy(bytes).into_owned())
                    .await
            }
            Event::File(spool) => capture.omit_frame(spool.len() as usize).await,
            Event::Abort => {}
        }
    }
    send_sse_event(tx, event).await;
    Ok(())
}

pub(super) async fn send_named_sse_json(
    tx: &mpsc::Sender<Event>,
    name: &str,
    data: Value,
) -> AppResult<()> {
    send_sse_json(tx, Some(name), &data).await
}
