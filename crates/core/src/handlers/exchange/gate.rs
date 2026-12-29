//! Holds the answer back until the upstream produced output. A failure before that point can still
//! move the request to another channel, because the client has seen nothing.

use super::deliver::Shown;
use super::errors::{Failure, broken_stream, client_gone, reported_failure};
use super::*;
use crate::upstream::FailureResponse;
use crate::upstream::reader::EventReader;
use crate::urp::{EventKind, StreamEvent, codec::has_native_output};

/// A stream whose first output arrived, or whose client left, with everything read so far.
pub(super) struct Opened {
    pub(super) held: Vec<Vec<StreamEvent>>,
    pub(super) reader: Box<EventReader>,
}

/// More events than this without any output mean a broken upstream.
const MAX_HELD_EVENTS: usize = 256;

/// Reads up to the first output. `accept` runs once the upstream accepted the request.
pub(super) async fn open(
    call: &Call,
    mut reader: Box<EventReader>,
    response: FailureResponse,
    accept: impl Fn(),
    record: &dyn RequestRecord,
) -> Result<Opened, Failure> {
    // Gemini counts hidden thoughts long before the first word.
    let mut shown = Shown::default();
    let mut held = Vec::new();
    let mut count = 0;
    loop {
        let events = match reader.next().await {
            Ok(Some(events)) => events,
            Ok(None) if reader.meter().is_cut && !reader.has_answer() => {
                return Err(client_gone().into());
            }
            // There is no output to wait for any more.
            Ok(None) if reader.meter().is_cut => return Ok(Opened { held, reader }),
            Ok(None) => return Err(broken_stream(ended_early(), response)),
            Err(error) => return Err(broken_stream(error, response)),
        };
        shown.update(record, &reader);
        for event in &events {
            match &event.kind {
                EventKind::Error { error } => {
                    return Err(reported_failure(error, response, call.mask));
                }
                EventKind::Start { .. } => accept(),
                _ => {}
            }
        }
        let has_output = events.iter().any(is_output);
        count += events.len();
        held.push(events);
        if has_output {
            accept();
            return Ok(Opened { held, reader });
        }
        if count > MAX_HELD_EVENTS {
            let error = AppError::new(
                StatusCode::BAD_GATEWAY,
                "upstream_control_overflow",
                "upstream sent too many control events before its first output",
            );
            let error = error.with_type("server_error");
            return Err(Failure::new(error, Some(RetryableFailureClass::Transient)));
        }
    }
}

fn ended_early() -> AppError {
    AppError::new(
        StatusCode::BAD_GATEWAY,
        "upstream_stream_error",
        "upstream stream ended before its first output event",
    )
}

/// A node counts from its start, because an empty thought already shows that the model works.
fn is_output(event: &StreamEvent) -> bool {
    match &event.kind {
        EventKind::NodeStart { .. }
        | EventKind::NodeDelta { .. }
        | EventKind::NodeDone { .. }
        | EventKind::NodeAmend { .. }
        | EventKind::Done { .. } => true,
        EventKind::Start { .. }
        | EventKind::Progress { .. }
        | EventKind::MessageStart { .. }
        | EventKind::MessageDone { .. }
        | EventKind::Usage { .. }
        | EventKind::Error { .. }
        | EventKind::Echo { .. }
        | EventKind::Opaque { .. } => has_native_output(event),
    }
}
