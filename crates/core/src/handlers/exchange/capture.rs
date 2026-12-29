//! What a capture learns of an attempt besides the bytes on the wire.

use super::send::Arrival;
use super::*;

pub(in crate::handlers) fn describe(error: &AppError) -> Value {
    json!({
        "message": error.internal_message.as_ref().unwrap_or(&error.message),
        "code": error.upstream_code.as_ref().unwrap_or(&error.code),
        "status": error.upstream_status.unwrap_or(error.status.as_u16()),
    })
}

impl Arrival {
    pub(super) fn end_recording(&mut self, error: Option<Value>) {
        // A client socket keeps its turn, and with it the recorder, until the next one.
        if let Some(turn) = &self.turn {
            turn.stop_recording();
        }
        if let Some(tap) = self.tap.take() {
            tap.end(error);
        }
    }
}
