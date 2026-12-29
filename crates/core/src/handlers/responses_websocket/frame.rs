//! Parses what a client sends.

use super::*;
use crate::keyed_hash::Digest;
use tokio_tungstenite::tungstenite::Utf8Bytes;

/// A frame of the client.
pub(super) struct WsFrame {
    pub(super) event: Result<Map<String, Value>, WsError>,
    /// The strings that went to disk.
    pub(super) payload: Option<Arc<crate::payload::Payload>>,
    /// The start of the conversation, which `event` then lacks.
    pub(super) known: Option<ItemHistory>,
}

impl WsFrame {
    /// `scope` says whose conversations the frame may continue.
    pub(super) async fn read(text: Utf8Bytes, scope: Digest) -> Self {
        if text.len() <= crate::payload::CHUNK
            || crate::payload::contains_spool_marker_bytes(text.as_bytes())
        {
            return Self::whole(parse_ws_event(&text));
        }
        tokio::task::spawn_blocking(move || parse_large_ws_event(text, &scope))
            .await
            .unwrap_or_else(|_| Self::whole(Err(WsError::invalid("invalid JSON"))))
    }

    fn whole(event: Result<Map<String, Value>, WsError>) -> Self {
        Self {
            event,
            payload: None,
            known: None,
        }
    }
}

fn parse_ws_event(text: &Utf8Bytes) -> Result<Map<String, Value>, WsError> {
    match serde_json::from_str::<Value>(text.as_str()) {
        Ok(Value::Object(event)) => Ok(event),
        Ok(_) => Err(WsError::invalid("WebSocket event must be a JSON object")),
        Err(err) => Err(WsError::invalid(format!("invalid JSON: {err}"))),
    }
}

/// Parses a large (>64 KiB) incoming WS JSON frame. Strings over 64 KiB go into a single shared
/// `Payload` spool file.
fn parse_large_ws_event(text: Utf8Bytes, scope: &Digest) -> WsFrame {
    if let Some(frame) = transcript::read_create(text.as_str(), scope) {
        return frame;
    }
    let payload = Arc::new(crate::payload::Payload::default());
    let mut input = crate::payload::JsonInput::new(payload.clone());
    let keep_fallback = text.len() >= 4 * 1024 * 1024;
    let push_res = input.push_str(text.as_str());
    let stream_res = match push_res {
        Ok(()) => {
            if !keep_fallback {
                drop(text);
                return finalize_ws_event(input.finish(), payload, None);
            }
            input.finish()
        }
        Err(err) => Err(err),
    };
    finalize_ws_event(stream_res, payload, Some(text))
}

fn finalize_ws_event(
    res: Result<Value, crate::payload::ReadError>,
    payload: Arc<crate::payload::Payload>,
    fallback_text: Option<Utf8Bytes>,
) -> WsFrame {
    match (res, fallback_text) {
        (Ok(Value::Object(event)), _) => WsFrame {
            payload: (!payload.is_empty()).then_some(payload),
            ..WsFrame::whole(Ok(event))
        },
        (Ok(_), _) => WsFrame::whole(Err(WsError::invalid(
            "WebSocket event must be a JSON object",
        ))),
        (
            Err(crate::payload::ReadError::JsonLimit { .. } | crate::payload::ReadError::Spool(_)),
            Some(text),
        ) => WsFrame::whole(parse_ws_event(&text)),
        (Err(err), _) => WsFrame::whole(Err(WsError::invalid(format!("invalid JSON: {err}")))),
    }
}
